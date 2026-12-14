//! Pure per-connection stream bookkeeping. All fields are private, so the
//! invariant `running.epoch(s) == Some(e) implies epochs[s] == Some(e)`
//! holds by construction, and the revision moves only through the CAS
//! method `commit_revision` (or explicit adoption of a pushed revision).
use crate::types::{Code, Epoch, Revision, Stream};
use crate::wire::RunningStreams;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamSession {
    running: RunningStreams,
    epochs: [Option<Epoch>; 2],
    revision: Revision,
}

impl StreamSession {
    pub fn new(revision: Revision) -> Self {
        Self {
            running: RunningStreams::default(),
            epochs: [None, None],
            revision,
        }
    }
    pub fn running(&self) -> RunningStreams {
        self.running
    }
    pub fn epoch_of(&self, stream: Stream) -> Option<Epoch> {
        self.epochs[stream.index()]
    }
    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// A start is valid only while its epoch is strictly greater than every
    /// epoch ever started on that stream. Ordering is plain `u32`, with no
    /// signed-wrap ambiguity: once an epoch reaches `u32::MAX` the stream's
    /// epoch space is exhausted and every later start is rejected.
    pub fn validate_start(&self, stream: Stream, epoch: Epoch) -> Result<(), Code> {
        if let Some(previous) = self.epochs[stream.index()]
            && epoch.get() <= previous.get()
        {
            return Err(Code::Invalid);
        }
        Ok(())
    }

    pub fn start(&mut self, stream: Stream, epoch: Epoch) -> Result<(), Code> {
        self.validate_start(stream, epoch)?;
        self.epochs[stream.index()] = Some(epoch);
        self.running = self.running.with_stream(stream, Some(epoch));
        Ok(())
    }

    /// Stops the stream but keeps its epoch high-water mark, so a stale
    /// replayed Start after a stop is still rejected.
    pub fn stop(&mut self, stream: Stream) {
        self.running = self.running.with_stream(stream, None);
    }

    /// Revision compare-and-swap: increments only when `expected` is the
    /// current revision, saturating at `u64::MAX`.
    pub fn commit_revision(&mut self, expected: Revision) -> Result<Revision, Code> {
        if expected != self.revision {
            return Err(Code::RevisionConflict);
        }
        self.revision = Revision(self.revision.0.saturating_add(1));
        Ok(self.revision)
    }

    /// Adopts a revision pushed by the authoritative side.
    pub fn adopt_revision(&mut self, revision: Revision) {
        self.revision = revision;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn epoch(value: u32) -> Epoch {
        Epoch::new(value).expect("nonzero epoch")
    }

    #[test]
    fn epochs_only_move_forward_and_stop_keeps_the_mark() {
        let mut session = StreamSession::new(Revision(42));
        session.start(Stream::Mic, epoch(10)).unwrap();
        session.start(Stream::Playback, epoch(1)).unwrap();
        assert_eq!(session.running().mic, Some(epoch(10)));
        assert_eq!(session.start(Stream::Mic, epoch(10)), Err(Code::Invalid));
        session.stop(Stream::Mic);
        session.stop(Stream::Mic);
        assert_eq!(session.start(Stream::Mic, epoch(9)), Err(Code::Invalid));
        session.start(Stream::Mic, epoch(11)).unwrap();
        assert_eq!(session.epoch_of(Stream::Mic), Some(epoch(11)));
    }

    #[test]
    fn epoch_space_exhaustion_at_max() {
        let mut session = StreamSession::default();
        session.start(Stream::Mic, Epoch::MAX).unwrap();
        assert_eq!(session.start(Stream::Mic, Epoch::MAX), Err(Code::Invalid));
        assert_eq!(
            session.validate_start(Stream::Mic, epoch(1)),
            Err(Code::Invalid)
        );
    }

    #[test]
    fn revision_cas_rejects_stale_expected() {
        let mut session = StreamSession::new(Revision(42));
        assert_eq!(
            session.commit_revision(Revision(41)),
            Err(Code::RevisionConflict)
        );
        assert_eq!(session.commit_revision(Revision(42)), Ok(Revision(43)));
        assert_eq!(
            session.commit_revision(Revision(42)),
            Err(Code::RevisionConflict)
        );
        session.adopt_revision(Revision(u64::MAX));
        assert_eq!(
            session.commit_revision(Revision(u64::MAX)),
            Ok(Revision(u64::MAX))
        );
    }

    #[derive(Clone, Copy, Debug)]
    enum Op {
        Start(Stream, u32),
        Stop(Stream),
        Commit(u64),
        Adopt(u64),
    }

    proptest! {
        #[test]
        fn sequences_preserve_invariants(
            ops in prop::collection::vec(
                prop_oneof![
                    (any::<bool>().prop_map(|playback| if playback { Stream::Playback } else { Stream::Mic }),
                     prop_oneof![Just(0u32), Just(1), Just(2), Just(3), Just(10), Just(u32::MAX), any::<u32>()])
                        .prop_map(|(stream, value)| Op::Start(stream, value)),
                    any::<bool>().prop_map(|playback| Op::Stop(if playback { Stream::Playback } else { Stream::Mic })),
                    (0u64..4).prop_map(Op::Commit),
                    (0u64..4).prop_map(Op::Adopt),
                ],
                0..64,
            )
        ) {
            let mut session = StreamSession::default();
            let mut highest: [Option<u32>; 2] = [None, None];
            for op in ops {
                match op {
                    Op::Start(stream, value) => {
                        let before = session.clone();
                        match Epoch::new(value) {
                            None => {} // epoch 0 is unrepresentable; nothing was attempted
                            Some(epoch) => {
                                let result = session.start(stream, epoch);
                                match highest[stream.index()] {
                                    Some(mark) if value <= mark => {
                                        prop_assert_eq!(result, Err(Code::Invalid));
                                        prop_assert_eq!(&session, &before);
                                    }
                                    _ => {
                                        prop_assert_eq!(result, Ok(()));
                                        highest[stream.index()] = Some(value);
                                    }
                                }
                            }
                        }
                    }
                    Op::Stop(stream) => session.stop(stream),
                    Op::Commit(expected) => {
                        let revision_before = session.revision();
                        let result = session.commit_revision(Revision(expected));
                        if expected == revision_before.0 {
                            prop_assert_eq!(result, Ok(Revision(expected.saturating_add(1))));
                        } else {
                            prop_assert_eq!(result, Err(Code::RevisionConflict));
                            prop_assert_eq!(session.revision(), revision_before);
                        }
                    }
                    Op::Adopt(revision) => session.adopt_revision(Revision(revision)),
                }
                for stream in Stream::ALL {
                    if let Some(running_epoch) = session.running().epoch(stream) {
                        prop_assert_eq!(session.epoch_of(stream), Some(running_epoch));
                        prop_assert_eq!(highest[stream.index()], Some(running_epoch.get().get()));
                    }
                }
            }
        }
    }
}
