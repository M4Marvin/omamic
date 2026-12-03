#include "minwavert.h"
#include "public.h"

// Supported capture format: 48 kHz, 32-bit IEEE float, mono or stereo.
static KSDATARANGE_AUDIO g_WaveCaptureRanges[] = {
    {
        {
            sizeof(KSDATARANGE_AUDIO),
            0,
            0,
            0,
            STATICGUIDOF(KSDATAFORMAT_TYPE_AUDIO),
            STATICGUIDOF(KSDATAFORMAT_SUBTYPE_IEEE_FLOAT),
            STATICGUIDOF(KSDATAFORMAT_SPECIFIER_WAVEFORMATEX)
        },
        2, // MaximumChannels (1 = mono, 2 = stereo)
        OMAMIC_VAD_BITS_PER_SAMPLE,
        OMAMIC_VAD_BITS_PER_SAMPLE,
        OMAMIC_VAD_SAMPLE_RATE,
        OMAMIC_VAD_SAMPLE_RATE
    }
};

static PKSDATARANGE g_WaveCaptureRangePtrs[] = {
    PKSDATARANGE(&g_WaveCaptureRanges[0])
};

static KSDATARANGE g_WaveBridgeRanges[] = {
    {
        sizeof(KSDATARANGE),
        0,
        0,
        0,
        STATICGUIDOF(KSDATAFORMAT_TYPE_AUDIO),
        STATICGUIDOF(KSDATAFORMAT_SUBTYPE_ANALOG),
        STATICGUIDOF(KSDATAFORMAT_SPECIFIER_NONE)
    }
};

static PKSDATARANGE g_WaveBridgeRangePtrs[] = {
    &g_WaveBridgeRanges[0]
};

static PCPIN_DESCRIPTOR g_WavePins[] = {
    // Pin 0: WaveRT capture host streaming pin
    {
        1, 1, 0, NULL,
        {
            0, NULL, 0, NULL,
            SIZEOF_ARRAY(g_WaveCaptureRangePtrs), g_WaveCaptureRangePtrs,
            KSPIN_DATAFLOW_OUT,
            KSPIN_COMMUNICATION_SINK,
            &KSCATEGORY_AUDIO,
            &KSAUDFNAME_RECORDING_CONTROL,
            0
        }
    },
    // Pin 1: Bridge pin from topology
    {
        0, 0, 0, NULL,
        {
            0, NULL, 0, NULL,
            SIZEOF_ARRAY(g_WaveBridgeRangePtrs), g_WaveBridgeRangePtrs,
            KSPIN_DATAFLOW_IN,
            KSPIN_COMMUNICATION_NONE,
            &KSCATEGORY_AUDIO,
            NULL,
            0
        }
    }
};

static PCCONNECTION_DESCRIPTOR g_WaveConnections[] = {
    { PCFILTER_NODE, 1, PCFILTER_NODE, 0 }
};

static PCFILTER_DESCRIPTOR g_WaveFilterDescriptor = {
    0,
    NULL,
    sizeof(PCPIN_DESCRIPTOR),
    SIZEOF_ARRAY(g_WavePins),
    g_WavePins,
    sizeof(PCNODE_DESCRIPTOR),
    0,
    NULL,
    SIZEOF_ARRAY(g_WaveConnections),
    g_WaveConnections,
    0,
    NULL
};

class CMiniportWaveRtStreamOmamicVad;

class CMiniportWaveRtOmamicVad : public IMiniportWaveRT, public CUnknown {
public:
    DECLARE_STD_UNKNOWN();
    explicit CMiniportWaveRtOmamicVad(PUNKNOWN UnknownOuter) : CUnknown(UnknownOuter) {}
    ~CMiniportWaveRtOmamicVad() override = default;

    void SetRing(POMAMIC_VAD_RING Ring) { m_Ring = Ring; }
    POMAMIC_VAD_RING Ring() const { return m_Ring; }

    IMP_IMiniportWaveRT;

private:
    PPORTWAVERT m_Port = NULL;
    POMAMIC_VAD_RING m_Ring = NULL;
};

STDMETHODIMP CMiniportWaveRtOmamicVad::NonDelegatingQueryInterface(REFIID Interface, PVOID* Object) {
    if (IsEqualGUIDAligned(Interface, IID_IUnknown)) {
        *Object = PVOID(PUNKNOWN(PMINIPORTWAVERT(this)));
    } else if (IsEqualGUIDAligned(Interface, IID_IMiniport)) {
        *Object = PVOID(PMINIPORT(this));
    } else if (IsEqualGUIDAligned(Interface, IID_IMiniportWaveRT)) {
        *Object = PVOID(PMINIPORTWAVERT(this));
    } else {
        *Object = NULL;
        return STATUS_INVALID_PARAMETER;
    }
    PUNKNOWN(*Object)->AddRef();
    return STATUS_SUCCESS;
}

class CMiniportWaveRtStreamOmamicVad :
    public IMiniportWaveRTStreamNotification,
    public CUnknown
{
public:
    DECLARE_STD_UNKNOWN();
    explicit CMiniportWaveRtStreamOmamicVad(PUNKNOWN UnknownOuter) : CUnknown(UnknownOuter) {}
    ~CMiniportWaveRtStreamOmamicVad() override;

    NTSTATUS Init(
        _In_ CMiniportWaveRtOmamicVad* Miniport,
        _In_ PPORTWAVERTSTREAM PortStream,
        _In_ ULONG Channels
    );

    IMP_IMiniportWaveRTStream;
    IMP_IMiniportWaveRTStreamNotification;

private:
    static KDEFERRED_ROUTINE TimerDpc;
    void OnTimerTick();

    CMiniportWaveRtOmamicVad* m_Miniport = NULL;
    PPORTWAVERTSTREAM m_PortStream = NULL;
    PMDL m_Mdl = NULL;
    PUCHAR m_Buffer = NULL;
    ULONG m_BufferBytes = 0;
    ULONG m_Channels = 1;
    ULONG m_BlockAlign = 4;
    ULONG m_BytePos = 0;
    KSSTATE m_State = KSSTATE_STOP;
    PKEVENT m_NotificationEvent = NULL;
    ULONG m_NotificationsPerBuffer = 0;
    ULONG m_PacketsWritten = 0;
    KTIMER m_Timer{};
    KDPC m_Dpc{};
    BOOLEAN m_TimerActive = FALSE;
    LONGLONG m_StartQpc = 0;
    LONGLONG m_QpcFreq = 0;
};

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::NonDelegatingQueryInterface(REFIID Interface, PVOID* Object) {
    if (IsEqualGUIDAligned(Interface, IID_IUnknown)) {
        *Object = PVOID(PUNKNOWN(PMINIPORTWAVERTSTREAMNOTIFICATION(this)));
    } else if (IsEqualGUIDAligned(Interface, IID_IMiniportWaveRTStream)) {
        *Object = PVOID(PMINIPORTWAVERTSTREAM(this));
    } else if (IsEqualGUIDAligned(Interface, IID_IMiniportWaveRTStreamNotification)) {
        *Object = PVOID(PMINIPORTWAVERTSTREAMNOTIFICATION(this));
    } else {
        *Object = NULL;
        return STATUS_INVALID_PARAMETER;
    }
    PUNKNOWN(*Object)->AddRef();
    return STATUS_SUCCESS;
}

CMiniportWaveRtStreamOmamicVad::~CMiniportWaveRtStreamOmamicVad() {
    if (m_TimerActive) {
        KeCancelTimer(&m_Timer);
        KeFlushQueuedDpcs();
        m_TimerActive = FALSE;
    }
    if (m_Mdl) {
        m_PortStream->FreePagesFromMdl(m_Mdl);
        m_Mdl = NULL;
        m_Buffer = NULL;
    }
    if (m_Miniport && m_Miniport->Ring()) {
        InterlockedDecrement(&m_Miniport->Ring()->ActiveStreams);
    }
    if (m_PortStream) {
        m_PortStream->Release();
        m_PortStream = NULL;
    }
    if (m_Miniport) {
        m_Miniport->Release();
        m_Miniport = NULL;
    }
}

NTSTATUS CMiniportWaveRtStreamOmamicVad::Init(
    _In_ CMiniportWaveRtOmamicVad* Miniport,
    _In_ PPORTWAVERTSTREAM PortStream,
    _In_ ULONG Channels
) {
    m_Miniport = Miniport;
    m_Miniport->AddRef();
    m_PortStream = PortStream;
    m_PortStream->AddRef();
    m_Channels = Channels;
    m_BlockAlign = Channels * sizeof(float);
    KeInitializeTimerEx(&m_Timer, SynchronizationTimer);
    KeInitializeDpc(&m_Dpc, TimerDpc, this);
    if (m_Miniport->Ring()) {
        InterlockedIncrement(&m_Miniport->Ring()->ActiveStreams);
    }
    return STATUS_SUCCESS;
}

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::AllocateAudioBuffer(
    ULONG RequestedSize,
    PMDL* AudioBufferMdl,
    ULONG* ActualSize,
    ULONG* OffsetFromFirstPage,
    MEMORY_CACHING_TYPE* CacheType
) {
    ULONG aligned = RequestedSize - (RequestedSize % m_BlockAlign);
    if (aligned < m_BlockAlign * 480) {
        aligned = m_BlockAlign * 480;
    }
    PHYSICAL_ADDRESS highAddr{};
    highAddr.QuadPart = -1LL;
    PMDL mdl = m_PortStream->AllocatePagesForMdl(
        highAddr,
        aligned
    );
    if (!mdl) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }
    PUCHAR va = (PUCHAR)m_PortStream->MapAllocatedPages(mdl, MmCached);
    if (!va) {
        m_PortStream->FreePagesFromMdl(mdl);
        return STATUS_INSUFFICIENT_RESOURCES;
    }
    RtlZeroMemory(va, aligned);
    m_Mdl = mdl;
    m_Buffer = va;
    m_BufferBytes = aligned;
    m_BytePos = 0;

    *AudioBufferMdl = mdl;
    *ActualSize = aligned;
    *OffsetFromFirstPage = 0;
    *CacheType = MmCached;
    return STATUS_SUCCESS;
}

STDMETHODIMP_(void) CMiniportWaveRtStreamOmamicVad::FreeAudioBuffer(PMDL AudioBufferMdl, ULONG BufferSize) {
    UNREFERENCED_PARAMETER(BufferSize);
    if (m_Buffer && AudioBufferMdl == m_Mdl) {
        m_PortStream->UnmapAllocatedPages(m_Buffer, m_Mdl);
        m_Buffer = NULL;
    }
    if (AudioBufferMdl) {
        m_PortStream->FreePagesFromMdl(AudioBufferMdl);
        if (AudioBufferMdl == m_Mdl) {
            m_Mdl = NULL;
        }
    }
}

STDMETHODIMP_(NTSTATUS) CMiniportWaveRtStreamOmamicVad::AllocateBufferWithNotification(
    ULONG NotificationCount,
    ULONG RequestedSize,
    PMDL* AudioBufferMdl,
    ULONG* ActualSize,
    ULONG* OffsetFromFirstPage,
    MEMORY_CACHING_TYPE* CacheType
) {
    m_NotificationsPerBuffer = NotificationCount;
    return AllocateAudioBuffer(RequestedSize, AudioBufferMdl, ActualSize, OffsetFromFirstPage, CacheType);
}

STDMETHODIMP_(void) CMiniportWaveRtStreamOmamicVad::FreeBufferWithNotification(
    PMDL AudioBufferMdl,
    ULONG BufferSize
) {
    m_NotificationsPerBuffer = 0;
    FreeAudioBuffer(AudioBufferMdl, BufferSize);
}

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::RegisterNotificationEvent(PKEVENT NotificationEvent) {
    m_NotificationEvent = NotificationEvent;
    return STATUS_SUCCESS;
}

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::UnregisterNotificationEvent(PKEVENT NotificationEvent) {
    if (m_NotificationEvent == NotificationEvent) {
        m_NotificationEvent = NULL;
    }
    return STATUS_SUCCESS;
}

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::GetClockRegister(PKSRTAUDIO_HWREGISTER Register) {
    UNREFERENCED_PARAMETER(Register);
    return STATUS_NOT_IMPLEMENTED;
}

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::GetPositionRegister(PKSRTAUDIO_HWREGISTER Register) {
    UNREFERENCED_PARAMETER(Register);
    return STATUS_NOT_IMPLEMENTED;
}

STDMETHODIMP_(void) CMiniportWaveRtStreamOmamicVad::GetHWLatency(PKSRTAUDIO_HWLATENCY hwLatency) {
    hwLatency->FifoSize = 0;
    hwLatency->ChipsetDelay = 0;
    hwLatency->CodecDelay = 0;
}

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::GetPosition(PKSAUDIO_POSITION Position) {
    if (m_State == KSSTATE_RUN && m_BufferBytes > 0 && m_QpcFreq > 0) {
        LARGE_INTEGER now = KeQueryPerformanceCounter(NULL);
        LONGLONG elapsed = now.QuadPart - m_StartQpc;
        ULONGLONG bytesPerSec = (ULONGLONG)OMAMIC_VAD_SAMPLE_RATE * m_BlockAlign;
        ULONGLONG totalBytes = (ULONGLONG)((elapsed * (LONGLONG)bytesPerSec) / m_QpcFreq);
        totalBytes -= (totalBytes % m_BlockAlign);
        Position->PlayOffset = totalBytes % m_BufferBytes;
        Position->WriteOffset = Position->PlayOffset;
    } else {
        Position->PlayOffset = m_BytePos;
        Position->WriteOffset = m_BytePos;
    }
    return STATUS_SUCCESS;
}

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::SetFormat(PKSDATAFORMAT DataFormat) {
    if (!DataFormat || DataFormat->FormatSize < sizeof(KSDATAFORMAT_WAVEFORMATEX)) {
        return STATUS_INVALID_PARAMETER;
    }
    PKSDATAFORMAT_WAVEFORMATEX wf = PKSDATAFORMAT_WAVEFORMATEX(DataFormat);
    if (wf->WaveFormatEx.nSamplesPerSec != OMAMIC_VAD_SAMPLE_RATE ||
        wf->WaveFormatEx.wBitsPerSample != OMAMIC_VAD_BITS_PER_SAMPLE ||
        (wf->WaveFormatEx.nChannels != 1 && wf->WaveFormatEx.nChannels != 2)) {
        return STATUS_INVALID_PARAMETER;
    }
    m_Channels = wf->WaveFormatEx.nChannels;
    m_BlockAlign = m_Channels * sizeof(float);
    return STATUS_SUCCESS;
}

STDMETHODIMP CMiniportWaveRtStreamOmamicVad::SetState(KSSTATE State) {
    if (State == m_State) {
        return STATUS_SUCCESS;
    }
    m_State = State;
    if (State == KSSTATE_RUN) {
        LARGE_INTEGER freq;
        LARGE_INTEGER now = KeQueryPerformanceCounter(&freq);
        m_StartQpc = now.QuadPart;
        m_QpcFreq = freq.QuadPart;
        m_BytePos = 0;
        m_PacketsWritten = 0;
        if (m_Buffer && m_BufferBytes > 0) {
            RtlZeroMemory(m_Buffer, m_BufferBytes);
        }
        LARGE_INTEGER due;
        due.QuadPart = -100000LL; // 10 ms initial due time
        m_TimerActive = TRUE;
        KeSetTimerEx(&m_Timer, due, 10, &m_Dpc);
    } else if (State == KSSTATE_PAUSE || State == KSSTATE_STOP) {
        if (m_TimerActive) {
            KeCancelTimer(&m_Timer);
            m_TimerActive = FALSE;
        }
        if (State == KSSTATE_STOP && m_Buffer && m_BufferBytes > 0) {
            RtlZeroMemory(m_Buffer, m_BufferBytes);
            m_BytePos = 0;
        }
    }
    return STATUS_SUCCESS;
}

void CMiniportWaveRtStreamOmamicVad::TimerDpc(
    PKDPC Dpc,
    PVOID DeferredContext,
    PVOID SystemArgument1,
    PVOID SystemArgument2
) {
    UNREFERENCED_PARAMETER(Dpc);
    UNREFERENCED_PARAMETER(SystemArgument1);
    UNREFERENCED_PARAMETER(SystemArgument2);
    auto* self = static_cast<CMiniportWaveRtStreamOmamicVad*>(DeferredContext);
    if (self) {
        self->OnTimerTick();
    }
}

void CMiniportWaveRtStreamOmamicVad::OnTimerTick() {
    if (m_State != KSSTATE_RUN || !m_Buffer || m_BufferBytes == 0 || !m_Miniport->Ring()) {
        return;
    }
    // Feed 10 ms (480 frames) per timer period, wrapping cleanly around the WaveRT cyclic buffer.
    const ULONG frames = 480;
    ULONG bytesToWrite = frames * m_BlockAlign;
    if (bytesToWrite > m_BufferBytes) {
        bytesToWrite = m_BufferBytes;
    }
    ULONG firstBytes = m_BufferBytes - m_BytePos;
    if (firstBytes >= bytesToWrite) {
        OmamicRingReadInterleavedF32(
            m_Miniport->Ring(),
            reinterpret_cast<float*>(m_Buffer + m_BytePos),
            bytesToWrite / m_BlockAlign,
            m_Channels
        );
    } else {
        ULONG firstFrames = firstBytes / m_BlockAlign;
        ULONG secondFrames = (bytesToWrite - firstBytes) / m_BlockAlign;
        if (firstFrames > 0) {
            OmamicRingReadInterleavedF32(
                m_Miniport->Ring(),
                reinterpret_cast<float*>(m_Buffer + m_BytePos),
                firstFrames,
                m_Channels
            );
        }
        if (secondFrames > 0) {
            OmamicRingReadInterleavedF32(
                m_Miniport->Ring(),
                reinterpret_cast<float*>(m_Buffer),
                secondFrames,
                m_Channels
            );
        }
    }
    m_BytePos = (m_BytePos + bytesToWrite) % m_BufferBytes;
    m_PacketsWritten++;

    if (m_NotificationEvent) {
        KeSetEvent(m_NotificationEvent, 0, FALSE);
    }
}

STDMETHODIMP CMiniportWaveRtOmamicVad::Init(
    PUNKNOWN UnknownAdapter,
    PRESOURCELIST ResourceList,
    PPORTWAVERT Port
) {
    UNREFERENCED_PARAMETER(UnknownAdapter);
    UNREFERENCED_PARAMETER(ResourceList);
    m_Port = Port;
    return STATUS_SUCCESS;
}

STDMETHODIMP CMiniportWaveRtOmamicVad::GetDescription(PPCFILTER_DESCRIPTOR* Description) {
    *Description = &g_WaveFilterDescriptor;
    return STATUS_SUCCESS;
}

STDMETHODIMP CMiniportWaveRtOmamicVad::GetDeviceDescription(PDEVICE_DESCRIPTION DeviceDescription) {
    RtlZeroMemory(DeviceDescription, sizeof(*DeviceDescription));
    DeviceDescription->Version = DEVICE_DESCRIPTION_VERSION;
    DeviceDescription->Master = TRUE;
    DeviceDescription->ScatterGather = TRUE;
    DeviceDescription->Dma32BitAddresses = TRUE;
    DeviceDescription->Dma64BitAddresses = TRUE;
    DeviceDescription->InterfaceType = Internal;
    DeviceDescription->MaximumLength = 0x100000;
    return STATUS_SUCCESS;
}

STDMETHODIMP CMiniportWaveRtOmamicVad::DataRangeIntersection(
    ULONG PinId,
    PKSDATARANGE ClientDataRange,
    PKSDATARANGE MyDataRange,
    ULONG OutputBufferLength,
    PVOID ResultantFormat,
    PULONG ResultantFormatLength
) {
    UNREFERENCED_PARAMETER(PinId);
    UNREFERENCED_PARAMETER(ClientDataRange);
    UNREFERENCED_PARAMETER(MyDataRange);
    UNREFERENCED_PARAMETER(OutputBufferLength);
    UNREFERENCED_PARAMETER(ResultantFormat);
    UNREFERENCED_PARAMETER(ResultantFormatLength);
    return STATUS_NOT_IMPLEMENTED;
}

STDMETHODIMP CMiniportWaveRtOmamicVad::NewStream(
    PMINIPORTWAVERTSTREAM* OutStream,
    PPORTWAVERTSTREAM PortStream,
    ULONG Pin,
    BOOLEAN Capture,
    PKSDATAFORMAT DataFormat
) {
    if (!Capture || Pin != 0 || !DataFormat) {
        return STATUS_INVALID_PARAMETER;
    }
    if (DataFormat->FormatSize < sizeof(KSDATAFORMAT_WAVEFORMATEX)) {
        return STATUS_INVALID_PARAMETER;
    }
    PKSDATAFORMAT_WAVEFORMATEX wf = PKSDATAFORMAT_WAVEFORMATEX(DataFormat);
    if (wf->WaveFormatEx.nSamplesPerSec != OMAMIC_VAD_SAMPLE_RATE ||
        wf->WaveFormatEx.wBitsPerSample != OMAMIC_VAD_BITS_PER_SAMPLE ||
        (wf->WaveFormatEx.nChannels != 1 && wf->WaveFormatEx.nChannels != 2)) {
        return STATUS_NOT_SUPPORTED;
    }
    auto* stream = new (NonPagedPoolNx, 'sOmO') CMiniportWaveRtStreamOmamicVad(NULL);
    if (!stream) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }
    NTSTATUS status = stream->Init(this, PortStream, wf->WaveFormatEx.nChannels);
    if (!NT_SUCCESS(status)) {
        stream->Release();
        return status;
    }
    *OutStream = PMINIPORTWAVERTSTREAM(PMINIPORTWAVERTSTREAMNOTIFICATION(stream));
    (*OutStream)->AddRef();
    return STATUS_SUCCESS;
}

NTSTATUS CreateMiniportWaveRtOmamicVad(
    _Out_ PUNKNOWN* Unknown,
    _In_ REFCLSID ClassId,
    _In_opt_ PUNKNOWN UnknownOuter,
    _In_ POOL_TYPE PoolType,
    _In_ POMAMIC_VAD_RING SharedRing
) {
    UNREFERENCED_PARAMETER(ClassId);
    auto* obj = new (PoolType, 'wOmO') CMiniportWaveRtOmamicVad(UnknownOuter);
    if (!obj) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }
    obj->SetRing(SharedRing);
    *Unknown = PUNKNOWN(PMINIPORTWAVERT(obj));
    (*Unknown)->AddRef();
    return STATUS_SUCCESS;
}
