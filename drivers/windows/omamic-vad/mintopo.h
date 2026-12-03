#pragma once

#include <portcls.h>
#include <stdunk.h>
#include <ksmedia.h>

NTSTATUS CreateMiniportTopologyOmamicVad(
    _Out_ PUNKNOWN* Unknown,
    _In_ REFCLSID ClassId,
    _In_opt_ PUNKNOWN UnknownOuter,
    _In_ POOL_TYPE PoolType
);
