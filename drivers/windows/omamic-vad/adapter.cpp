#include <initguid.h>
#include <portcls.h>
#include <wdm.h>
#include "public.h"
#include "ringbuffer.h"
#include "mintopo.h"
#include "minwavert.h"

#define OMAMIC_MAX_SUBDEVICES 2

struct OMAMIC_DEVICE_CONTEXT {
    OMAMIC_VAD_RING Ring;
    UNICODE_STRING InterfaceSymLink;
    BOOLEAN InterfaceRegistered;
    BOOLEAN InterfaceEnabled;
};

static OMAMIC_DEVICE_CONTEXT g_DeviceContext{};
static PDRIVER_DISPATCH g_PortClsCreate = NULL;
static PDRIVER_DISPATCH g_PortClsClose = NULL;
static PDRIVER_DISPATCH g_PortClsDeviceControl = NULL;
static PDRIVER_DISPATCH g_PortClsPnp = NULL;
static PDRIVER_DISPATCH g_PortClsPower = NULL;

static NTSTATUS OmamicCreate(PDEVICE_OBJECT DeviceObject, PIRP Irp) {
    PIO_STACK_LOCATION stack = IoGetCurrentIrpStackLocation(Irp);
    // Direct user-mode opens on our control interface have no KS reference string.
    if (stack && stack->FileObject && stack->FileObject->FileName.Length == 0) {
        Irp->IoStatus.Status = STATUS_SUCCESS;
        Irp->IoStatus.Information = 0;
        IoCompleteRequest(Irp, IO_NO_INCREMENT);
        return STATUS_SUCCESS;
    }
    return g_PortClsCreate ? g_PortClsCreate(DeviceObject, Irp) : PcDispatchIrp(DeviceObject, Irp);
}

static NTSTATUS OmamicClose(PDEVICE_OBJECT DeviceObject, PIRP Irp) {
    PIO_STACK_LOCATION stack = IoGetCurrentIrpStackLocation(Irp);
    if (stack && stack->FileObject && stack->FileObject->FileName.Length == 0) {
        Irp->IoStatus.Status = STATUS_SUCCESS;
        Irp->IoStatus.Information = 0;
        IoCompleteRequest(Irp, IO_NO_INCREMENT);
        return STATUS_SUCCESS;
    }
    return g_PortClsClose ? g_PortClsClose(DeviceObject, Irp) : PcDispatchIrp(DeviceObject, Irp);
}

static NTSTATUS OmamicDeviceControl(PDEVICE_OBJECT DeviceObject, PIRP Irp) {
    PIO_STACK_LOCATION stack = IoGetCurrentIrpStackLocation(Irp);
    ULONG code = stack->Parameters.DeviceIoControl.IoControlCode;

    switch (code) {
    case IOCTL_OMAMIC_VAD_WRITE_PCM: {
        ULONG inLen = stack->Parameters.DeviceIoControl.InputBufferLength;
        if (inLen == 0 || (inLen % sizeof(float)) != 0 || !Irp->AssociatedIrp.SystemBuffer) {
            Irp->IoStatus.Status = STATUS_INVALID_PARAMETER;
            Irp->IoStatus.Information = 0;
            IoCompleteRequest(Irp, IO_NO_INCREMENT);
            return STATUS_INVALID_PARAMETER;
        }
        ULONG frames = inLen / sizeof(float);
        OmamicRingWriteMonoF32(
            &g_DeviceContext.Ring,
            static_cast<const float*>(Irp->AssociatedIrp.SystemBuffer),
            frames
        );
        Irp->IoStatus.Status = STATUS_SUCCESS;
        Irp->IoStatus.Information = 0;
        IoCompleteRequest(Irp, IO_NO_INCREMENT);
        return STATUS_SUCCESS;
    }
    case IOCTL_OMAMIC_VAD_RESET: {
        OmamicRingReset(&g_DeviceContext.Ring);
        Irp->IoStatus.Status = STATUS_SUCCESS;
        Irp->IoStatus.Information = 0;
        IoCompleteRequest(Irp, IO_NO_INCREMENT);
        return STATUS_SUCCESS;
    }
    case IOCTL_OMAMIC_VAD_GET_STATS: {
        ULONG outLen = stack->Parameters.DeviceIoControl.OutputBufferLength;
        if (outLen < sizeof(OMAMIC_VAD_STATS) || !Irp->AssociatedIrp.SystemBuffer) {
            Irp->IoStatus.Status = STATUS_BUFFER_TOO_SMALL;
            Irp->IoStatus.Information = sizeof(OMAMIC_VAD_STATS);
            IoCompleteRequest(Irp, IO_NO_INCREMENT);
            return STATUS_BUFFER_TOO_SMALL;
        }
        OmamicRingGetStats(
            &g_DeviceContext.Ring,
            static_cast<POMAMIC_VAD_STATS>(Irp->AssociatedIrp.SystemBuffer)
        );
        Irp->IoStatus.Status = STATUS_SUCCESS;
        Irp->IoStatus.Information = sizeof(OMAMIC_VAD_STATS);
        IoCompleteRequest(Irp, IO_NO_INCREMENT);
        return STATUS_SUCCESS;
    }
    default:
        return g_PortClsDeviceControl
            ? g_PortClsDeviceControl(DeviceObject, Irp)
            : PcDispatchIrp(DeviceObject, Irp);
    }
}

static NTSTATUS OmamicPnp(PDEVICE_OBJECT DeviceObject, PIRP Irp) {
    PIO_STACK_LOCATION stack = IoGetCurrentIrpStackLocation(Irp);
    if (stack && stack->MinorFunction == IRP_MN_REMOVE_DEVICE) {
        if (g_DeviceContext.InterfaceEnabled) {
            IoSetDeviceInterfaceState(&g_DeviceContext.InterfaceSymLink, FALSE);
            g_DeviceContext.InterfaceEnabled = FALSE;
        }
        if (g_DeviceContext.InterfaceRegistered) {
            RtlFreeUnicodeString(&g_DeviceContext.InterfaceSymLink);
            g_DeviceContext.InterfaceRegistered = FALSE;
        }
    }
    return g_PortClsPnp ? g_PortClsPnp(DeviceObject, Irp) : PcDispatchIrp(DeviceObject, Irp);
}

static NTSTATUS OmamicPower(PDEVICE_OBJECT DeviceObject, PIRP Irp) {
    PIO_STACK_LOCATION stack = IoGetCurrentIrpStackLocation(Irp);
    if (stack && stack->MinorFunction == IRP_MN_SET_POWER &&
        stack->Parameters.Power.Type == SystemPowerState &&
        stack->Parameters.Power.State.SystemState > PowerSystemWorking) {
        // Clear pending audio on sleep so resume never plays stale samples.
        OmamicRingReset(&g_DeviceContext.Ring);
    }
    return g_PortClsPower ? g_PortClsPower(DeviceObject, Irp) : PcDispatchIrp(DeviceObject, Irp);
}

static NTSTATUS StartDevice(
    _In_ PDEVICE_OBJECT DeviceObject,
    _In_ PIRP Irp,
    _In_ PRESOURCELIST ResourceList
) {
    UNREFERENCED_PARAMETER(Irp);

    PPORT portWave = NULL;
    PPORT portTopo = NULL;
    PUNKNOWN miniWave = NULL;
    PUNKNOWN miniTopo = NULL;
    NTSTATUS status = STATUS_SUCCESS;

    status = PcNewPort(&portWave, CLSID_PortWaveRT);
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }
    status = CreateMiniportWaveRtOmamicVad(
        &miniWave,
        CLSID_MiniportDriverDMusUART, // unused parameter
        NULL,
        NonPagedPoolNx,
        &g_DeviceContext.Ring
    );
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }
    status = portWave->Init(DeviceObject, Irp, miniWave, NULL, ResourceList);
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }
    status = PcRegisterSubdevice(DeviceObject, L"WaveMic", portWave);
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }

    status = PcNewPort(&portTopo, CLSID_PortTopology);
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }
    status = CreateMiniportTopologyOmamicVad(&miniTopo, CLSID_MiniportDriverDMusUART, NULL, NonPagedPoolNx);
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }
    status = portTopo->Init(DeviceObject, Irp, miniTopo, NULL, ResourceList);
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }
    status = PcRegisterSubdevice(DeviceObject, L"TopologyMic", portTopo);
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }

    status = PcRegisterPhysicalConnection(
        DeviceObject,
        portTopo,
        1,
        portWave,
        1
    );
    if (!NT_SUCCESS(status)) {
        goto Cleanup;
    }

    if (g_DeviceContext.InterfaceRegistered && !g_DeviceContext.InterfaceEnabled) {
        status = IoSetDeviceInterfaceState(&g_DeviceContext.InterfaceSymLink, TRUE);
        if (NT_SUCCESS(status)) {
            g_DeviceContext.InterfaceEnabled = TRUE;
        }
    }

Cleanup:
    if (miniTopo) miniTopo->Release();
    if (portTopo) portTopo->Release();
    if (miniWave) miniWave->Release();
    if (portWave) portWave->Release();
    return status;
}

static NTSTATUS AddDevice(_In_ PDRIVER_OBJECT DriverObject, _In_ PDEVICE_OBJECT PhysicalDeviceObject) {
    OmamicRingInit(&g_DeviceContext.Ring);
    NTSTATUS status = PcAddAdapterDevice(
        DriverObject,
        PhysicalDeviceObject,
        StartDevice,
        OMAMIC_MAX_SUBDEVICES,
        0
    );
    if (!NT_SUCCESS(status)) {
        return status;
    }

    NTSTATUS ifaceStatus = IoRegisterDeviceInterface(
        PhysicalDeviceObject,
        &GUID_OMAMIC_VAD_INTERFACE,
        NULL,
        &g_DeviceContext.InterfaceSymLink
    );
    if (NT_SUCCESS(ifaceStatus)) {
        g_DeviceContext.InterfaceRegistered = TRUE;
    }
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS DriverEntry(_In_ PDRIVER_OBJECT DriverObject, _In_ PUNICODE_STRING RegistryPath) {
    NTSTATUS status = PcInitializeAdapterDriver(
        DriverObject,
        RegistryPath,
        AddDevice
    );
    if (!NT_SUCCESS(status)) {
        return status;
    }

    g_PortClsCreate = DriverObject->MajorFunction[IRP_MJ_CREATE];
    g_PortClsClose = DriverObject->MajorFunction[IRP_MJ_CLOSE];
    g_PortClsDeviceControl = DriverObject->MajorFunction[IRP_MJ_DEVICE_CONTROL];
    g_PortClsPnp = DriverObject->MajorFunction[IRP_MJ_PNP];
    g_PortClsPower = DriverObject->MajorFunction[IRP_MJ_POWER];

    DriverObject->MajorFunction[IRP_MJ_CREATE] = OmamicCreate;
    DriverObject->MajorFunction[IRP_MJ_CLOSE] = OmamicClose;
    DriverObject->MajorFunction[IRP_MJ_DEVICE_CONTROL] = OmamicDeviceControl;
    DriverObject->MajorFunction[IRP_MJ_PNP] = OmamicPnp;
    DriverObject->MajorFunction[IRP_MJ_POWER] = OmamicPower;

    return STATUS_SUCCESS;
}
