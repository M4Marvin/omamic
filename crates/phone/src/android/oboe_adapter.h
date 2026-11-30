#pragma once
#include <stdint.h>

struct omamic;
struct omamicInfo {
    int32_t input_rate, output_rate;
    int32_t input_exclusive, output_exclusive, input_low_latency, output_low_latency;
    int32_t input_buffer, input_xruns, output_buffer, output_xruns, error, source;
};
// The realtime callbacks live in the engine's library, which may be a
// different shared object from this adapter: they arrive as pointers.
typedef void (*OmamicCapture)(void *bridge, const float *samples, int frames);
typedef void (*OmamicRender)(void *bridge, float *samples, int frames);
typedef void (*OmamicFault)(void *bridge);
extern "C" {
omamic *omamic_audio_open(void *bridge, bool mic, bool playback, int input, int output,
                           int source, OmamicCapture capture, OmamicRender render, OmamicFault fault);
int omamic_audio_start(omamic *audio);
void omamic_audio_info(omamic *audio, omamicInfo *info);
void omamic_audio_close(omamic *audio);
}
