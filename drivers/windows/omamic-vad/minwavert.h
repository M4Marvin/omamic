#pragma once

#include <portcls.h>
#include <stdunk.h>
#include <ksmedia.h>
#include "ringbuffer.h"

NTSTATUS CreateMiniportWaveRtOmamicVad(
    _Out_ PUNKNOWN* Unknown,
    _In_ REFCLSID ClassId,
    _In_opt_ PUNKNOWN UnknownOuter,
    _In_ POOL_TYPE PoolType,
    _In_ POMAMIC_VAD_RING SharedRing
);
