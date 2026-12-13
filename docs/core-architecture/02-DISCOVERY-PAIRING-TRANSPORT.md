# 02 — Discovery, Pairing, USB Transport, QUIC/TLS, Identity

Scope: code only. Primary files are the assigned set. Cross-file citations (`crates/core/src/protocol.rs`, `crates/core/src/session.rs`, `crates/desktop/src/platform.rs`, `android/.../SessionViewModel.kt`, `android/.../ComputersScreen.kt`) are used only where an assigned file calls into them and the called definition fixes a constant, format, or wiring fact. Cross-cited wiring facts are labelled as such where they matter. Unread-by-assignment definitions whose semantics live outside the assigned/cross-cited lines are marked `[UNVERIFIED / AMBIGUOUS]`.

## 1. Discovery

### 1.1 Desktop mDNS advertisement (mdns-sd)

- Service type string is exactly `"_omamic._udp.local."` (`crates/desktop/src/discovery.rs:14::Publisher::try_new`).
- Advertised DNS-SD instance name is the `name` argument verbatim (`crates/desktop/src/discovery.rs:14::Publisher::try_new`); the production caller passes `computer_name()` computed once in `listen` (`crates/desktop/src/server.rs:209::listen`, `crates/desktop/src/server.rs:230::listen`).
- `computer_name()` reads env `HOSTNAME`, else `COMPUTERNAME`, else `/proc/sys/kernel/hostname`, trims whitespace, accepts it only if non-empty, byte length `<= 63`, and no control chars, else falls back to `"omamic computer"` (`crates/desktop/src/server.rs:28::computer_name`).
- Host name argument is `format!("{}.", mdns_host(id)?)` (`crates/desktop/src/discovery.rs:10::Publisher::try_new`); `mdns_host` returns `omamic-{first 16 chars of id}.local` or `None` if `id` has fewer than 16 chars (`crates/core/src/protocol.rs:18::mdns_host`). A `None` host aborts publisher construction with error `"device id"` (`crates/desktop/src/discovery.rs:12::Publisher::try_new`).
- No explicit host/IP argument beyond that host name: `ServiceInfo::new(type, name, &host, "", port, txt)` passes empty string as the third-from-last argument position shown in code (`crates/desktop/src/discovery.rs:14::Publisher::try_new`).
- TXT/application properties are exactly two entries, inserted in this order: `("v", VERSION.to_string())` and `("id", id)` (`crates/desktop/src/discovery.rs:20::Publisher::try_new`); `VERSION` is `1u8` (`crates/core/src/protocol.rs:7::VERSION`), so the wire value of `v` is `"1"`.
- `id` at the production caller is the full lower-case hex SHA-256 fingerprint string of the desktop certificate (`crates/desktop/src/server.rs:210::listen`: `fingerprint(&identity.lock().unwrap().certificate).to_string()`).
- `.enable_addr_auto()` is chained on the `ServiceInfo` builder (`crates/desktop/src/discovery.rs:25::Publisher::try_new`); the assigned code contains no further address-selection logic — what `enable_addr_auto` enumerates is `[UNVERIFIED / AMBIGUOUS]` from these files.
- Registration: `ServiceDaemon::new()?` then `daemon.register(info)`; on register error the daemon is shut down (`let _ = daemon.shutdown()`) and the error is returned (`crates/desktop/src/discovery.rs:26::Publisher::try_new`).
- Advertised port is the already-bound QUIC endpoint's actual local port, `endpoint.local_addr()?.port()` (`crates/desktop/src/server.rs:212::listen`), passed to `Publisher::start` (`crates/desktop/src/server.rs:230::listen`). With the persisted default bind `0.0.0.0:47165` (`crates/desktop/src/identity.rs:101::load_or_create`) this is `47165`; `PORT` is `47165u16` (`crates/core/src/protocol.rs:9::PORT`).
- Async entry point runs the blocking constructor on the blocking pool: `tokio::task::spawn_blocking(move || Self::try_new(&name, &id, port)).await?` (`crates/desktop/src/discovery.rs:36::Publisher::start`).
- Kill switch: if env var `OMAMIC_DISABLE_DISCOVERY` is present (any value, `is_some()`), `try_new` returns `Ok(Self(None))` and registers nothing, with no log line in this file (`crates/desktop/src/discovery.rs:7::Publisher::try_new`).
- Teardown: `Publisher` wraps `Option<ServiceDaemon>` (`crates/desktop/src/discovery.rs:3::Publisher`); `Drop` calls `daemon.shutdown()` and discards its result (`crates/desktop/src/discovery.rs:42::Publisher::drop`).
- Lifecycle in production: created exactly once at engine start (`crates/desktop/src/server.rs:229::listen`); the only in-code refresh path is the suspend/resume handler (see §1.4).

### 1.2 Android NSD browsing

- Service type browsed is exactly `"_omamic._udp."` with `NsdManager.PROTOCOL_DNS_SD` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:144::NearbyDiscovery.start`).
- `onServiceFound` accepts only services whose `serviceType.startsWith("_omamic._udp")` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:113::NearbyDiscovery.onServiceFound`) and silently drops the event if `found.size >= 64` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:114::NearbyDiscovery.onServiceFound`).
- Everything is confined to a worker `Handler`; `start()`/`stop()`/`refresh()` re-post to that handler if called from another looper (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:70::NearbyDiscovery.start`, `android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:324::NearbyDiscovery.stop`).
- Two resolution strategies by API level:
  - API >= 34: `watch(info)` registers an `NsdManager.ServiceInfoCallback` per service name (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:195::NearbyDiscovery.watch`, `:230::NearbyDiscovery.watch`).
  - API < 34: serial `resolveService` queue — one at a time, `resolving` flag, per-request timeout runnable posted with delay `5000` ms (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:238::NearbyDiscovery.resolveNext`, `:263::NearbyDiscovery.resolveNext`), tokens `epoch`/`resolution` invalidate stale callbacks (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:240::NearbyDiscovery.resolveNext`).
- API >= 34 updates are batched: `onServiceUpdated` stages the latest `NsdServiceInfo` per service name and schedules `flushStaged` after `FLUSH_MS = 100L` ms (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:19::NearbyDiscovery.FLUSH_MS`, `:206::NearbyDiscovery.onServiceUpdated`, `:184::NearbyDiscovery.flushStaged`).
- `flushStaged` parses each staged record; parse success overwrites `entries[name]`, parse failure (`null`) removes `entries[name]`, then publishes once (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:187::NearbyDiscovery.flushStaged`).
- `onServiceLost` removes the service from `found`, `staged`, the resolve queue, and `entries`, unregisters the API-34 callback, and publishes (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:127::NearbyDiscovery.onServiceLost`). The API-34 callback's own `onServiceLost()` removes the entry and publishes (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:219::NearbyDiscovery.onServiceLost`).
- `publish()` groups entries by `fingerprint`, merges all endpoints of the group with `distinct()`, and emits the first merged entry with `endpoint = endpoints.first()` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:151::NearbyDiscovery.publish`). Entry order therefore decides the primary endpoint (see §2.3).
- Stop/clear: `clear()` bumps `epoch` and `resolution`, cancels timeout/flusher runnables, clears `staged./found/entries/queue`, unregisters all API-34 callbacks, and publishes the resulting (empty) list (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:163::NearbyDiscovery.clear`). `stop()` sets `wanted=false`, clears, nulls the listener, and calls `stopServiceDiscovery` inside `runCatching` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:324::NearbyDiscovery.stop`).
- Restart behaviour: `onDiscoveryStopped` re-calls `start()` (via `runCatching`) if `wanted` is still true (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:99::NearbyDiscovery.onDiscoveryStopped`); `onStartDiscoveryFailed` calls `stop()` and reports `R.string.discovery_failed` with the code (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:81::NearbyDiscovery.onStartDiscoveryFailed`); `onStopDiscoveryFailed` nulls the listener and clears (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:90::NearbyDiscovery.onStopDiscoveryFailed`).
- Staleness: there is no TTL, timestamp, or periodic re-validation anywhere in `NearbyDiscovery` — an entry leaves `entries` only via `onServiceLost`, callback `onServiceLost`, a failed parse at flush, or `clear()` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:127::NearbyDiscovery.onServiceLost`, `:184::NearbyDiscovery.flushStaged`, `:163::NearbyDiscovery.clear`).

### 1.3 Android record parsing (TXT → candidate)

Verbatim parse rules in `parse(info, addresses)` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:288::NearbyDiscovery.parse`):

- `v` attribute: `info.attributes["v"]?.toString(Charsets.UTF_8)`, must fully match regex `[0-9]{1,3}` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:21::NearbyDiscovery.VERSION`, `:289::NearbyDiscovery.parse`).
- `id` attribute: `info.attributes["id"]?.toString(Charsets.UTF_8)?.lowercase()`, must fully match `[0-9a-f]{64}` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:24::NearbyDiscovery.FINGERPRINT`, `:290::NearbyDiscovery.parse`). An upper-case advertised `id` therefore still parses (lower-cased first); the desktop always advertises lower-case (see §1.1).
- Port must satisfy `info.port in 1024..65535`, else the record is rejected (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:294::NearbyDiscovery.parse`).
- Any failure of version/fingerprint/port returns `null` for the whole record (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:291::NearbyDiscovery.parse`).
- Address filtering: `isAnyLocalAddress || isMulticastAddress` are dropped (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:299::NearbyDiscovery.parse`).
- Ordering: `.sortedBy { it is Inet6Address }` — all IPv4 addresses before all IPv6 addresses; original NSD order is otherwise preserved (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:300::NearbyDiscovery.parse`).
- IPv6 endpoint string: `"[${host.hostAddress?.substringBefore('%')}${scope}]:${info.port}"` where `scope` is `"%$scopeId"` if `host.scopeId != 0` else `""` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:302::NearbyDiscovery.parse`). The zone is the numeric `scopeId`, not an interface name.
- IPv4 endpoint string: `"${host.hostAddress}:${info.port}"` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:306::NearbyDiscovery.parse`).
- Endpoints are `distinct()`-ed and capped with `.take(16)` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:308::NearbyDiscovery.parse`); a record with zero surviving endpoints yields no candidate (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:310::NearbyDiscovery.parse`).
- Candidate name is `info.serviceName.take(64)` (first 64 UTF-16 code units, Kotlin `String.take`) (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:311::NearbyDiscovery.parse`).
- Compatibility is string equality of the advertised version against the native protocol version string: `compatible get() = version == PROTOCOL_VERSION`, `newer get() = version.toInt() > PROTOCOL_VERSION.toInt()` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:16::NearbyDiscovery.PROTOCOL_VERSION`, `:34::NearbyDiscovery.compatible`, `:38::NearbyDiscovery.newer`). Note `"01"` would parse (regex allows it) but compare unequal to `"1"`.

Candidate type, verbatim (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:26::NearbyComputer`):

```kotlin
@Immutable
internal data class NearbyComputer(
    val name: String,
    val fingerprint: String,
    val endpoint: String,
    val endpoints: List<String> = listOf(endpoint),
    val version: String = PROTOCOL_VERSION,
)
```

### 1.4 Desktop address/IP change handling, suspend/resume

- The pairing-URI endpoint IP is computed once at startup by `detect_lan_ipv4()` and baked into `ui.set_pairing_info` once (`crates/desktop/src/server.rs:213::listen`, `:214::listen`, `:222::listen`); no code path in `server.rs` recomputes it afterwards.
- `detect_lan_ipv4()` opens a UDP socket bound to `0.0.0.0:0`, `connect("1.1.1.1:80")`, and returns the socket's local IPv4 if it is a `SocketAddrV4` and not unspecified; otherwise returns `127.0.0.1` (`crates/desktop/src/server.rs:582::detect_lan_ipv4`). No packet is sent by `connect` on UDP; the chosen address is the default-route source address for `1.1.1.1`.
- Suspend event only logs (`crates/desktop/src/server.rs:252::listen`).
- Resume event: up to 5 bind attempts to the original `bind_addr` with backoff starting at `100ms`, doubling each iteration (`crates/desktop/src/server.rs:257::listen`); each successful `UdpSocket::bind` is passed to `endpoint.rebind(sock)` (`crates/desktop/src/server.rs:260::listen`). Only if a rebind succeeds is the old `Publisher` dropped and a new one started with the pre-suspend `local_port` and `device_id` (`crates/desktop/src/server.rs:276::listen`); a failed mDNS re-register only logs a warning (`crates/desktop/src/server.rs:286::listen`). If all 5 rebinds fail, discovery is not touched (`crates/desktop/src/server.rs:259::listen` loop body).
- Outside suspend/resume there is no IP-change, interface-change, or hostname-change subscription in `server.rs`/`discovery.rs`; the advertised addresses after a plain DHCP/interface change depend entirely on mdns-sd's `enable_addr_auto` behaviour `[UNVERIFIED / AMBIGUOUS]` from these files, while the QR/manual endpoint string is provably frozen at startup (above).

## 2. USB transport (what the code actually does)

### 2.1 USB interface detection (`UsbRoutes.kt`)

- `UsbRoutes.interfaces()` enumerates `NetworkInterface.getNetworkInterfaces()`, keeps interfaces with `isUp && !isLoopback` whose name starts with `"rndis"`, `"usb"`, or `"ncm"` (`android/app/src/main/java/audio/omamic/UsbRoutes.kt:29::UsbRoutes.interfaces`).
- Per kept interface, only `Inet4Address` interface addresses are kept; `networkPrefixLength` must be in `1..32` (`android/app/src/main/java/audio/omamic/UsbRoutes.kt:40::UsbRoutes.interfaces`).
- Each result carries `UsbSubnet(addressInt, prefixLength)` built by folding the 4 address bytes big-endian (`android/app/src/main/java/audio/omamic/UsbRoutes.kt:49::UsbRoutes.interfaces`).
- `UsbSubnet.contains(endpoint)` extracts the host part before the last `:`, requires exactly 4 dot-separated decimal octets each `0..255` (parsed with `toIntOrNull`), computes mask `-1 shl (32 - prefixLength)` (mask `0` if prefix is `0`, unreachable via `interfaces()`), and returns masked-address equality (`android/app/src/main/java/audio/omamic/UsbRoutes.kt:6::UsbSubnet.contains`).
- `UsbRoutes.subnets()` is `interfaces()` wrapped in `runCatching{}.getOrDefault(emptyList())` — enumeration failure is indistinguishable from “no USB” (`android/app/src/main/java/audio/omamic/UsbRoutes.kt:59::UsbRoutes.subnets`).
- `UsbRoutes.prefer(computers, subnets)` stable-sorts each computer's distinct endpoints so endpoints contained in any USB subnet come first (key `0`), others after (key `1`), and sets `endpoint = endpoints.firstOrNull() ?: computer.endpoint` (`android/app/src/main/java/audio/omamic/UsbRoutes.kt:63::UsbRoutes.prefer`). Kotlin `sortedBy` is stable, so relative order inside each class is preserved.

### 2.2 USB-interface mDNS resolution (`UsbMdns.kt`)

- Entry point `UsbMdns.resolve(fingerprint, port, interfaces)` returns `null` immediately unless the fingerprint matches `[0-9a-f]{64}` and `port in 1024..65535` (`android/app/src/main/java/audio/omamic/UsbMdns.kt:13::UsbMdns.resolve`).
- Host to query is `mdnsHost(fingerprint)` (native helper); `null` → return `null` (`android/app/src/main/java/audio/omamic/UsbMdns.kt:15::UsbMdns.resolve`). Via the Rust definition this is `omamic-{first 16 hex chars}.local` (`crates/core/src/protocol.rs:18::mdns_host`).
- Query wire format (`query(host)`, `android/app/src/main/java/audio/omamic/UsbMdns.kt:49::UsbMdns.query`): 12-byte DNS header with byte 5 = `1` and all other header bytes `0` (i.e. RD flag set, QDCOUNT field zero in the first 12 bytes as built — the code never writes QDCOUNT=1 explicitly); then length-prefixed labels of `host`, a zero byte, QTYPE `0,1` (A), QCLASS `0x80,1` (IN with unicast-response bit) (`android/app/src/main/java/audio/omamic/UsbMdns.kt:51::UsbMdns.query`).
- Per USB interface, in list order: an unbound `MulticastSocket(null)` with `reuseAddress=true`, bound to `InetSocketAddress(usb.localAddress, 0)`, `networkInterface = usb.network`, `timeToLive = 1`, `soTimeout = 600` ms (`android/app/src/main/java/audio/omamic/UsbMdns.kt:21::UsbMdns.resolve`).
- Sends the query to `224.0.0.251:5353`; repeats the send+receive cycle `repeat(2)` times; each cycle receives until `600_000_000` ns (600 ms) from send, on `SocketTimeoutException` breaks to the next repeat (`android/app/src/main/java/audio/omamic/UsbMdns.kt:27::UsbMdns.resolve`). Any `IOException` per interface is swallowed (`catch (_: IOException) {}`) and the next interface is tried (`android/app/src/main/java/audio/omamic/UsbMdns.kt:44::UsbMdns.resolve`).
- A received packet is accepted only if `UsbMdns.address(...)` returns an IPv4 string **and** `"$address:$port"` is contained in that interface's subnet; the first such endpoint is returned immediately (`android/app/src/main/java/audio/omamic/UsbMdns.kt:38::UsbMdns.resolve`).
- Response parser `address(packet, length, host)`: rejects `length < 12` or QR bit clear (`packet[2] & 0x80 == 0`); skips QDCOUNT questions via a name decompressor (max 32 jumps, label length `<= 63`, compression pointers `0xc0`); total records = ANCOUNT+NSCOUNT+ARCOUNT (`word(6)+word(8)+word(10)`), `> 128` → `null`; accepts only records with case-insensitive name equality to `host`, TYPE `1` (A), CLASS `1` (with `0x8000` bit masked off), RDLENGTH `4`, and returns the dotted-quad of the 4 RDATA bytes; first match wins; any `IndexOutOfBoundsException` is caught by the enclosing `runCatching{}.getOrNull()` (`android/app/src/main/java/audio/omamic/UsbMdns.kt:64::UsbMdns.address`). AAAA (type 28) records are never returned — IPv4-only by construction.
- `[DEAD CODE]` Production reachability: in the current tree, `UsbMdns.resolve` has no caller outside its own file; the only references to `UsbMdns` outside `UsbMdns.kt` are the unit test's calls to `UsbMdns.address` (grep evidence: `UsbMdnsTest.kt` lines 20–22). The tether-interface mDNS fallback described by the file comment (“Android NSD may not browse” the tether interface, `android/app/src/main/java/audio/omamic/UsbMdns.kt:11::UsbMdns`) is therefore not executed by the shipped app flow.

### 2.3 USB-vs-Wi-Fi ordering and fallback — actual wiring

- `[DEAD CODE]` `UsbRoutes.interfaces()`, `UsbRoutes.subnets()`, and `UsbRoutes.prefer(...)` have no production caller in `android/app/src/main/java`; the only call sites are `UsbRoutesTest.kt` lines 15–18 (grep evidence). `prefer` is never applied to `NearbyDiscovery` results in production code.
- `[STUB]` Cross-cited wiring: `SessionViewModel` registers a `BroadcastReceiver` for `android.net.conn.TETHER_STATE_CHANGED` and `android.hardware.usb.action.USB_STATE` and funnels events into a conflated channel consumed by `usbLoop()` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:92::SessionViewModel.usbLoop`, `:578::SessionViewModel.followUsb`), but `followUsb()` is an empty body with comment `// simplified: no-op for now` and `reconnect_if_idle()` returns `false` unconditionally (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:578::SessionViewModel.followUsb`, `:568::SessionViewModel.reconnect_if_idle`). `onDiscovered(fingerprint, endpoint)` — the reconnect-discovery callback target — is likewise an empty `// simplified` body (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:564::SessionViewModel.onDiscovered`), and the second `NearbyDiscovery` instance (`reconnectDiscovery`) is never started in the file (grep evidence: only `screensDiscovery.start()` is invoked).
- Consequence for ordering: with `prefer` unwired, the primary endpoint of a discovered computer is whatever `publish()` puts first (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:151::NearbyDiscovery.publish`), i.e. NSD address order after the IPv4-before-IPv6 sort in `parse` (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:300::NearbyDiscovery.parse`). There is no USB-first reordering, no subnet containment check, and no flap damping in the production path.
- Consequence for reconnect-after-IP-change: `IdentityStore.updateAddress` (`android/app/src/main/java/audio/omamic/IdentityStore.kt:102::IdentityStore.updateAddress`) has no production caller (grep evidence), and its native target `registry_update_address` is therefore never fed from discovery in the shipped flow; a saved computer's stored endpoint is only rewritten by an explicit re-pair (`registry_remember`, `crates/phone/src/identity.rs:148::registry_remember`).

### 2.4 Local-network availability (`Connectivity.kt`) and tether screen (`UsbTether.kt`)

- `rememberLocalNetworkAvailable()` initializes state to `true` before any check (`android/app/src/main/java/audio/omamic/Connectivity.kt:23::rememberLocalNetworkAvailable`).
- `hasLocal()` is true iff any current network has transport Wi-Fi, or Ethernet, or (`SDK_INT >= 33` and transport USB) (`android/app/src/main/java/audio/omamic/Connectivity.kt:26::rememberLocalNetworkAvailable`). On API < 33 a USB tether network alone therefore reports “no local network”.
- The registered `NetworkRequest` mirrors the same three transports with the same API-33 gate on USB (`android/app/src/main/java/audio/omamic/Connectivity.kt:34::rememberLocalNetworkAvailable`); `onAvailable` sets state `true` unconditionally, `onLost` recomputes via `hasLocal()` (`android/app/src/main/java/audio/omamic/Connectivity.kt:43::rememberLocalNetworkAvailable`).
- `UsbTether.open(context)` tries, in order, action `android.settings.TETHER_SETTINGS`, `com.android.settings.TetherSettings`, `com.android.settings.Settings$TetherSettingsActivity`, each with `FLAG_ACTIVITY_NEW_TASK`, swallowing `ActivityNotFoundException`/`SecurityException` per attempt; returns `true` if any tether screen starts (`android/app/src/main/java/audio/omamic/UsbTether.kt:11::UsbTether.open`). If all three fail it tries `Settings.ACTION_WIRELESS_SETTINGS` then `ACTION_SETTINGS` but **discards the result** and returns `false` regardless (`android/app/src/main/java/audio/omamic/UsbTether.kt:32::UsbTether.open`) — the caller cannot distinguish “fallback screen opened” from “nothing opened”.

## 3. QUIC / TLS transport (`crates/core/src/transport.rs`)

### 3.1 Endpoint construction

- `server_endpoint(config, address)` / `client_endpoint(address)` both delegate to one `endpoint()` helper (`crates/core/src/transport.rs:13::server_endpoint`, `:20::client_endpoint`).
- `EndpointConfig` sets exactly `supported_versions(vec![1])` — QUIC version 1 only (`crates/core/src/transport.rs:27::endpoint`).
- Socket is `std::net::UdpSocket::bind(address)?` — the exact caller-supplied `SocketAddr`, no NIC pinning, no `0.0.0.0` rewriting inside `transport.rs` (`crates/core/src/transport.rs:29::endpoint`).
- On Linux/Android the bound socket gets `IP_TOS` = DSCP EF (`46 << 2 = 184`) via raw `setsockopt(IPPROTO_IP, IP_TOS, ...)`; the return value is ignored; on other platforms `mark_media_socket` is a no-op (`crates/core/src/transport.rs:43::mark_media_socket`, `:61::mark_media_socket`).
- Runtime is `Arc::new(quinn::TokioRuntime)` (`crates/core/src/transport.rs:35::endpoint`).

### 3.2 `TransportConfig` (shared by server and client, `limits()`)

All values verbatim from `crates/core/src/transport.rs:72::limits`:

| Setting | Code | Value |
|---|---|---|
| max concurrent bidi streams | `max_concurrent_bidi_streams(1u8.into())` (`:74`) | 1 |
| max concurrent uni streams | `max_concurrent_uni_streams(0u8.into())` (`:75`) | 0 |
| datagram receive buffer | `datagram_receive_buffer_size(Some(32 * MAX_DATAGRAM))` (`:76`) | `32 * 1100 = 35200` bytes (`MAX_DATAGRAM = 1100`, `crates/core/src/protocol.rs:11::MAX_DATAGRAM`) |
| datagram send buffer | `datagram_send_buffer_size(2 * MAX_DATAGRAM)` (`:77`) | `2200` bytes |
| stream receive window | `stream_receive_window((MAX_CONTROL as u32 + 4).into())` (`:78`) | `65540` bytes (`MAX_CONTROL = 65536`, `crates/core/src/protocol.rs:12::MAX_CONTROL`) |
| receive window | `receive_window((2 * MAX_CONTROL as u32).into())` (`:79`) | `131072` bytes |
| send window | `send_window(2 * MAX_CONTROL as u64)` (`:80`) | `131072` bytes |
| idle timeout | `max_idle_timeout(Some(10s.try_into().expect(...)))` (`:81`) | 10 s |
| keep-alive | `keep_alive_interval(Some(3s))` (`:86`) | 3 s |

- Congestion control, migration, max-UDP-payload, and all other `TransportConfig` fields are **not set** in `limits()` — quinn defaults apply (`crates/core/src/transport.rs:72::limits` contains no such calls). Exact quinn-default values are `[UNVERIFIED / AMBIGUOUS]` from this file.
- 0-RTT is disabled on both sides: server `tls.max_early_data_size = 0` (`crates/core/src/transport.rs:177::server`); client `tls.enable_early_data = false` (`crates/core/src/transport.rs:314::quic_client`).
- The single `expect` in `limits()` is on converting the constant 10 s into quinn's idle-timeout type, message `"ten seconds fits a QUIC idle timeout"` (`crates/core/src/transport.rs:84::limits`) — compile-time-constant input, not network-controlled.

### 3.3 Certificates

- Both sides generate with `rcgen::generate_simple_self_signed(vec!["omamic.local".into()])` — desktop at first identity creation (`crates/desktop/src/identity.rs:95::load_or_create`), phone at registry creation (`crates/phone/src/identity.rs:27::create_identity`). Stored bytes are `cert.der()` (DER) and `signing_key.serialize_der()` (PKCS#8 DER) (`crates/desktop/src/identity.rs:98::load_or_create`, `crates/phone/src/identity.rs:31::create_identity`).
- The only SAN ever requested in assigned code is the single DNS name `"omamic.local"`. Key algorithm, signature algorithm, `not_before`/`not_after`, serial, and key usage are **not stated in any assigned file** — they are whatever `rcgen::generate_simple_self_signed` defaults to for the pinned rcgen version `[UNVERIFIED / AMBIGUOUS]`. (The clock-clamp verifiers in §3.5 exist precisely because validity windows are not trusted.)
- Both sides connect with server name `"omamic.local"`: phone pairing `endpoint.connect(address, "omamic.local")` (`crates/phone/src/pairing.rs:260::exchange`); tests likewise (`crates/core/tests/secure_peers.rs:81::round_trip`).
- Certificate size cap enforced at verify/approve time: TLS verifiers reject `cert.len() > 4096` (`crates/core/src/transport.rs:126::PhoneVerifier::verify_client_cert`, `:199::ProvisionalDesktopVerifier::verify_server_cert`); desktop `Trust::approve` rejects `cert.len() > 4096` (`crates/core/src/session.rs:72::Trust::approve`).

### 3.4 TLS configuration (rustls)

- Crypto provider is explicitly `rustls::crypto::ring::default_provider()` for both builders (`crates/core/src/transport.rs:64::provider`); signature algorithms likewise from the ring provider (`crates/core/src/transport.rs:68::algorithms`).
- Server (`crates/core/src/transport.rs:168::server`): `ServerConfig::builder_with_provider(provider()).with_protocol_versions(&[&TLS13])?.with_client_cert_verifier(PhoneVerifier).with_single_cert(vec![cert], PrivatePkcs8KeyDer)`; then `tls.alpn_protocols = vec![ALPN.to_vec()]` where `ALPN = b"omamic/1"` (`crates/core/src/protocol.rs:8::ALPN`); `max_early_data_size = 0`. Wrapped in `QuicServerConfig`, transport config = `limits()`.
- Provisional client (`crates/core/src/transport.rs:243::provisional_client`): TLS 1.3 only, `.dangerous().with_custom_certificate_verifier(ProvisionalDesktopVerifier)`, client-auth cert = phone identity; then `quic_client()` sets ALPN `b"omamic/1"` and `enable_early_data = false`.
- Pinned client (`crates/core/src/transport.rs:300::client`): TLS 1.3 only, `.dangerous().with_custom_certificate_verifier(PinnedDesktopVerifier { pinned: desktop })`, client-auth cert = phone identity; same `quic_client()` tail.
- `peer_certificate(connection)` downcasts `peer_identity()` to `Vec<CertificateDer<'static>>`, requires chain length exactly `1`, returns `chain[0]` bytes (`crates/core/src/transport.rs:322::peer_certificate`).

### 3.5 The three verifiers (trust boundaries, signatures verbatim)

```rust
// crates/core/src/transport.rs:116
impl ClientCertVerifier for PhoneVerifier {
    fn verify_client_cert(&self, cert: &CertificateDer<'_>, chain: &[CertificateDer<'_>], now: UnixTime)
        -> Result<ClientCertVerified, rustls::Error>
}
```

- `PhoneVerifier` (desktop side, greetings): rejects non-empty `chain` or `cert.len() > 4096` with `"unauthorized phone"`, then builds an ephemeral `RootCertStore` containing **the presented cert itself** as its own anchor and runs `WebPkiClientVerifier::builder_with_provider(roots, provider())` over it (`crates/core/src/transport.rs:120::PhoneVerifier::verify_client_cert`). Effect: any single self-signed certificate (≤4096 B, empty chain) whose key signature chains to itself is accepted at TLS layer. Authorization is deferred to the application (`hub.trusted(&cert)` exact-byte check, see §4).
- Clock clamp (both `PhoneVerifier` and `ProvisionalDesktopVerifier`): on `InvalidCertificate(ExpiredContext{not_after})` retry verification at `not_after`; on `NotValidYetContext{not_before}` retry at `not_before`; if the clamped time equals `now`, return the original error; all other errors pass through (`crates/core/src/transport.rs:97::clamped_clock_time`, `:137::PhoneVerifier::verify_client_cert`, `:212::ProvisionalDesktopVerifier::verify_server_cert`). Validity-window trust is thus explicitly removed; signature possession is still checked by webpki/rustls.
- `ProvisionalDesktopVerifier` (phone side, pairing only): identical construction, rejects non-empty chain or `>4096` B, ephemeral root = presented cert, `WebPkiServerVerifier` checks cert against server name `"omamic.local"` (wrong-SAN rejection is test-pinned: `crates/core/src/transport.rs:556::tests::provisional_verifier_rejects_expired_cert_with_wrong_san`). Any self-signed cert with SAN `omamic.local` passes — generating one is a single rcgen call identical to the tests' `identity()` helper (`crates/core/tests/secure_peers.rs:16::identity`).
- `PinnedDesktopVerifier` (phone side, paired reconnects): byte-exact pinning, no chain/name/clock checks:

```rust
// crates/core/src/transport.rs:265
impl ServerCertVerifier for PinnedDesktopVerifier {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, chain: &[CertificateDer<'_>],
        _name: &ServerName<'_>, _ocsp: &[u8], _now: UnixTime)
        -> Result<ServerCertVerified, rustls::Error> {
        if !chain.is_empty() || cert.as_ref() != self.pinned.as_slice() {
            return Err(rustls::Error::General("not the pinned desktop".into()));
        }
        Ok(ServerCertVerified::assertion())
    }
}
```

- All three verifiers delegate `verify_tls12_signature`/`verify_tls13_signature` to `rustls::crypto::verify_tls12_signature` / `verify_tls13_signature` with ring `algorithms()` (`crates/core/src/transport.rs:147::PhoneVerifier::verify_tls12_signature` and equivalents at `:222`, `:279`), so the TLS handshake signature (private-key possession) is always genuinely verified; only chain/window/name trust differs.

### 3.6 Fingerprints

- Definition: `fingerprint(bytes) = Fingerprint(SHA256(bytes))` (`crates/core/src/session.rs:6::fingerprint`).
- Encoding: `Fingerprint`'s `Display` writes lower-case hex, two chars per byte, no separators (`crates/core/src/protocol/types.rs:12::hex`, `:22::impl Display for Fingerprint`) — 64 lower-case hex chars for SHA-256.
- Uses: desktop device ID for mDNS `id` TXT and QR `fp` (`crates/desktop/src/server.rs:210::listen`); phone `peer_certificate` comparison after pairing handshake (`crates/phone/src/pairing.rs:265::exchange`); short phone ID for logs/lists is `fingerprint(cert).to_string()[..8]` (`crates/desktop/src/pairing.rs:11::phone_id`).
- Comparisons are ordinary `==` on certificate bytes (desktop `Trust::contains`, `crates/core/src/session.rs:53::Trust::contains`) or on the 64-char hex `String` (phone `actual != expected.to_ascii_lowercase()`, `crates/phone/src/pairing.rs:266::exchange`). Both values are public (certificates/fingerprints are not secrets), so non-constant-time comparison leaks nothing here.

### 3.7 Control stream and media sender (transport-adjacent limits)

- `Control::write` has a 5 s `write_all` timeout and poisons the stream on error/timeout (`crates/core/src/transport.rs:369::Control::write`).
- `Control::read` applies a 5 s first-byte deadline (`CONTROL_READ_TIMEOUT`, `crates/core/src/transport.rs:333::CONTROL_READ_TIMEOUT`, `:385::Control::read`); later reads have no first-byte deadline but a started record must complete within 5 s of its first byte (`crates/core/src/transport.rs:436::Control::fill_to`).
- Framing: 4-byte big-endian length prefix (`crates/core/src/transport.rs:403::Control::read_before`); length `0` or `> MAX_CONTROL (65536)` poisons and errors (`crates/core/src/transport.rs:405::Control::read_before`). The `expect("four-byte prefix")` at `:404` operates on a fixed 4-byte slice — not attacker-controlled length.
- Rate limit: at most 32 records per 1 s sliding window, else poison + `"control rate"` error (`crates/core/src/transport.rs:410::Control::read_before`).
- `MediaSender` holds 8 preallocated `MAX_DATAGRAM` buffers (`crates/core/src/transport.rs:471::MEDIA_SLOTS`); `send` rejects packets larger than `min(connection.max_datagram_size().unwrap_or(0), MAX_DATAGRAM)`, yields once if all slots are in flight, else drops and counts (`crates/core/src/transport.rs:510::MediaSender::send`). The `expect("slot has no outstanding views")` at `:537` is reached only after selecting a slot whose `Arc::strong_count == 1` under `&mut self` (`crates/core/src/transport.rs:529::MediaSender::send`) — internally guarded, not peer-controlled.

## 4. Pairing protocol

### 4.1 Message types (wire)

Verbatim variants (`crates/core/src/protocol.rs:188::Message`):

```rust
PairRequest { id: DeviceId, name: String, commitment: [u8; 32], token: Option<String> }
PairNonce   { nonce: [u8; 32] }
PairReveal  { nonce: [u8; 32] }
PairResult  { id: DeviceId, outcome: PairOutcome }
```

- `DeviceId` is `pub struct DeviceId(pub [u8; 16])` (`crates/core/src/protocol/types.rs:6::DeviceId`); `PairOutcome` is `Accepted | Declined | Cancelled | Full | Unavailable` (`crates/core/src/protocol.rs:222::PairOutcome`).
- `PairRequest.token` has serde `default`, `skip_serializing_if = "Option::is_none"`, and a 64-char text bound (`crates/core/src/protocol.rs:193::Message::PairRequest`). It is never populated or consumed by any assigned caller (§4.7).

### 4.2 Handshake sequence (phone ↔ desktop, causal order)

Phone driver is `exchange()` (`crates/phone/src/pairing.rs:249::exchange`) running on thread `"omamic-pairing"` under a current-thread Tokio runtime (`crates/phone/src/pairing.rs:156::Pairing::new`); desktop driver is `pair()` called from `serve_connection` (`crates/desktop/src/server.rs:509::pair`).

1. Phone binds an ephemeral client socket: `"0.0.0.0:0"` if the target is IPv4 else `"[::]:0"` (`crates/phone/src/pairing.rs:228::pair`), builds `client_endpoint`, installs `provisional_client(phone_cert, phone_key)` (`crates/phone/src/pairing.rs:233::pair`).
2. Phone connects with 5 s timeout to `(address, "omamic.local")` (`crates/phone/src/pairing.rs:258::exchange`).
3. Phone extracts the presented desktop certificate via `peer_certificate` and computes `actual = fingerprint(desktop)` hex (`crates/phone/src/pairing.rs:264::exchange`). If `expected` is non-empty and `actual != expected.to_ascii_lowercase()`, the attempt fails immediately with `Failure::IdentityChanged` (`crates/phone/src/pairing.rs:266::exchange`). The expected-fingerprint check happens **after** TLS completes, and is skipped entirely when `expected == ""` (manual-IP path).
4. Phone generates `id: DeviceId = getrandom(16)` and `nonce: [u8;32] = getrandom(32)` (`crates/phone/src/pairing.rs:269::exchange`).
5. Phone opens the single bidi stream and writes `Record::new(1, PairRequest{ id, name, commitment: commitment(&nonce), token: None })` (`crates/phone/src/pairing.rs:274::exchange`), where `commitment(n) = SHA256("omamic pairing commitment" || n)` (`crates/core/src/session.rs:10::commitment`).
6. Desktop accepts the stream (5 s timeouts on accept and first read: `crates/desktop/src/server.rs:351::serve_connection`), extracts the peer (phone) certificate (`crates/desktop/src/server.rs:354::serve_connection`), and dispatches on `Message::PairRequest` to `pair()` (`crates/desktop/src/server.rs:355::serve_connection`). Any other first message that is not `GetState` from a trusted cert is refused with `Message::Error{Code::Unauthorized}` and a 2 s drain (`crates/desktop/src/server.rs:359::serve_connection`).
7. Desktop rejects `id == DeviceId::default()` (all-zero) with `"invalid pairing request"` (`crates/desktop/src/server.rs:527::pair`), then acquires the pairing permit via `hub.begin_pairing()?` (`crates/desktop/src/server.rs:530::pair`) **before** nonce exchange.
8. Desktop generates `nonce = getrandom(32)`, writes `PairNonce{nonce}`, reads `PairReveal` with 10 s timeout, and verifies `commitment(phone_nonce) == commitment_from_request` else `"pairing commitment mismatch"` (`crates/desktop/src/server.rs:636::exchange_nonces`). Note: the reveal's `request_id` is not checked (pattern matches message only, `crates/desktop/src/server.rs:647::exchange_nonces`).
9. Phone reads the reply with 10 s timeout, pattern-matches `PairNonce` (again without checking `request_id`, `crates/phone/src/pairing.rs:283::exchange`), writes `PairReveal{nonce}` (`crates/phone/src/pairing.rs:289::exchange`).
10. Both sides compute the verification code (§4.3): phone `verification_code(phone, &desktop, &nonce, &desktop_nonce)` (`crates/phone/src/pairing.rs:292::exchange`); desktop `verification_code(&cert, &hub.certificate(), &phone_nonce, &nonce)` (`crates/desktop/src/server.rs:534::pair`). Phone sets state `Reviewing{code}` (`crates/phone/src/pairing.rs:293::exchange`).
11. Desktop decides allow/decline (§4.5). Phone waits for `PairResult` with timeout `APPROVAL_WINDOW + 10s = 70s` (`crates/phone/src/pairing.rs:294::exchange`; `APPROVAL_WINDOW = 60s`, `crates/core/src/protocol.rs:14::APPROVAL_WINDOW`) and accepts the reply only if `request_id == 1` **and** `PairResult.id == id` (`crates/phone/src/pairing.rs:296::exchange`); anything else is `Failure::PairingUnavailable`.
12. Desktop writes `PairResult{id, outcome}`, finishes the send stream, and drains up to 2 s (`crates/desktop/src/server.rs:565::pair`).
13. Phone maps outcomes: `Accepted` → confirm-or-accept step (§4.4); `Declined → Failure::PairingDeclined`, `Full → Failure::PairingFull`, `Unavailable → Failure::PromptUnavailable`, `Cancelled → Failure::PairingUnavailable` (`crates/phone/src/pairing.rs:308::exchange`).
14. Cancellation at any point: the wrapper `select!` races `cancel.notified()` against the exchange (`crates/phone/src/pairing.rs:238::pair`); on cancel the endpoint is closed with `close::ENDED` and `wait_idle` is awaited up to 1 s so the desktop sees the close (`crates/phone/src/pairing.rs:244::pair`). Desktop-side, a closed connection makes the approval future resolve `Unanswered` and then `c.close_reason().is_some()` aborts with `"pairing cancelled"` and **no `PairResult`** (`crates/desktop/src/server.rs:559::pair`).

### 4.3 Six-digit code derivation (exact)

```rust
// crates/core/src/session.rs:18
pub fn verification_code(phone: &[u8], desktop: &[u8],
    phone_nonce: &[u8; 32], desktop_nonce: &[u8; 32]) -> String {
    let mut hash = Sha256::new().chain_update(b"omamic pairing code");
    for part in [phone, desktop, phone_nonce, desktop_nonce] {
        hash.update((part.len() as u32).to_be_bytes());
        hash.update(part);
    }
    let digest = hash.finalize();
    let value = u32::from_be_bytes(digest[..4].try_into().expect("four bytes")) % 1_000_000;
    format!("{:03} {:03}", value / 1000, value % 1000)
}
```

- Inputs in order: domain string `"omamic pairing code"`, then length-prefixed (BE u32) phone cert DER, desktop cert DER, phone nonce (32 B), desktop nonce (32 B) (`crates/core/src/session.rs:24::verification_code`).
- Truncation: first 4 digest bytes as BE u32, modulo 1_000_000 (~19.93 bits). Encoding: zero-padded `"NNN NNN"` (`crates/core/src/session.rs:31::verification_code`).
- There is no KDF/stretching and no timestamp/expiry field inside the code; its lifetime is bounded only by the surrounding timeouts: reveal read 10 s (`crates/desktop/src/server.rs:646::exchange_nonces`), desktop prompt 60 s (§4.5), phone `PairResult` wait 70 s (`crates/phone/src/pairing.rs:294::exchange`).
- The code is **never transmitted and never entered** by either side — it exists only as the two on-screen renderings (`Reviewing`/`Confirming` on the phone, `approval::Request.code` on desktop, `crates/desktop/src/server.rs:549::pair`). “Guessing” therefore has no oracle; the only code-related attack is active nonce grinding (§Issues).

### 4.4 Trust-on-first-use moments (asymmetric)

- **Desktop TOFU moment:** the instant hub persistence succeeds inside `settle() → hub.approve(...)` — before `PairResult` is written (`crates/desktop/src/server.rs:621::settle`, `:564::pair`, `:565::pair`). `Hub::approve` persists via `identity::save` first and only then replaces the in-memory trust (`crates/desktop/src/pairing.rs:212::Hub::persist`, `:229::Hub::persist`), so the desktop pin is durable before the phone is told.
- **Phone TOFU moment (non-trusted mode):** after `PairOutcome::Accepted`, phone sets `Confirming{code}` and awaits the human confirm notification with **no timeout** (`crates/phone/src/pairing.rs:312::exchange`); only then does it return `Accepted{certificate, endpoint, fingerprint}` (`crates/phone/src/pairing.rs:316::exchange`), which the Android layer persists via `registry_remember` (cross-cited `SessionViewModel.kt:261`).
- **Phone TOFU moment (trusted mode):** immediately on `PairOutcome::Accepted`, no `Confirming` state, no code comparison (`crates/phone/src/pairing.rs:310::exchange`). Test-pinned: `a_trusted_pairing_never_waits_for_confirmation` (`crates/phone/src/pairing.rs:440::tests`) and `a_computer_that_accepts_by_itself_is_not_pinned` (`crates/phone/src/pairing.rs:475::tests`).
- There is no rollback message: if the phone user refuses/cancels at `Confirming`, no protocol message tells the desktop; the endpoint close is the only signal (`crates/phone/src/pairing.rs:238::pair`), and desktop `pair()` has already returned `Ok` path-wise (trust persisted, `PairResult` sent). See Issues.

### 4.5 Desktop approval flow (`approval.rs` + `server.rs::pair`)

- Auto-approve conditions (checked once, after nonce exchange): `hub.trusted_mode() || ui.qr_pairing_active()` → `Some(Answer::Allowed)` with no prompt (`crates/desktop/src/server.rs:542::pair`).
  - `trusted_mode` is the daemon-wide bool from saved settings or `--trusted` (`crates/desktop/src/server.rs:72::Ports::trusted` comment, `crates/desktop/src/pairing.rs:47::Hub::trusted`, `:72::Hub::trusted_mode`).
  - `qr_pairing_active` is an `AtomicBool` defaulting `false` (`crates/desktop/src/ui_state.rs:18::UiState::qr_pairing_active`, `:39::UiState::qr_pairing_active` — cross-cited). In the desktop tree it is set `true` only by the Windows pairing window on show (`crates/desktop/src/windows/pairing_window.rs:66::show_or_focus`) and cleared on window-create failure (`:141`) and `WM_DESTROY` (`:300`) — cross-cited; no Linux setter exists in `crates/desktop/src` (grep evidence), so on Linux the QR-auto-approve branch is unreachable and every QR-initiated pairing still prompts.
- Prompt path: `approval::Request{ name, address: remote IP, code, replaces }` (`crates/desktop/src/server.rs:546::pair`), awaited with `abandoned = c.closed()` (`crates/desktop/src/server.rs:554::pair`), then re-checks `c.close_reason().is_some()` → abort without `PairResult` (`crates/desktop/src/server.rs:559::pair`).
- `replaces` is `None` if the requesting cert is already trusted, else `hub.replacement()` = least-recently-seen phone **only when the store is full** (`crates/desktop/src/server.rs:536::pair`, `crates/desktop/src/pairing.rs:133::Hub::replacement`, `crates/core/src/session.rs:57::Trust::least_recent` with `MAX_PHONES = 16`, `crates/core/src/session.rs:34::MAX_PHONES`).
- Prompt text: question `Allow “{name}” ({address}) to connect?`, details `Check that the phone shows {code}.` plus, when replacing, a paragraph naming the forgotten phone and `last used {days} days ago` (`crates/desktop/src/approval.rs:15::Request::question`, `:19::Request::details`). The `name` shown is the self-asserted `PairRequest.name` (see §4.8 and Issues). No phone fingerprint/short-id is shown in the prompt (the short id is computed only for the log line `who`, `crates/desktop/src/server.rs:532::pair`).
- Linux notification backend: requires `actions` capability or falls back to terminal (`crates/desktop/src/approval.rs:142::notification::ask`); `Notify("omamic", 0, "audio-input-microphone", question, details, ["allow","Allow","deny","Deny"], {"urgency": U8(2)}, 0)` (`crates/desktop/src/approval.rs:155::notification::ask`); races `APPROVAL_WINDOW` (60 s) and `abandoned`, then `CloseNotification` → `Unanswered` (`crates/desktop/src/approval.rs:171::notification::ask`); `NotificationClosed` reason `2` (user-dismissed) → `Declined`, other reasons → `Unanswered` (`crates/desktop/src/approval.rs:200::notification::answer`).
- Linux terminal fallback: single lifetime stdin reader thread feeding a `Mutex<mpsc::Receiver>` (capacity 1), drains stale lines, prints `{question}\n{details}\n[y/N] `, accepts only trimmed lower-case `"y"`/`"yes"` as allow, everything else declined; same 60 s/`abandoned` race → `Unanswered` (`crates/desktop/src/approval.rs:78::terminal::lines`, `:96::terminal::ask`).
- Windows toast backend: `approve()` maps toast error → `None` (→ `PairOutcome::Unavailable` downstream) with no fallback prompt (`crates/desktop/src/approval.rs:219::approve`); XML `launch="deny {id}"`, actions `allow {id}`/`deny {id}`, scenario `reminder`, expiry = now + `APPROVAL_WINDOW` as FILETIME (`crates/desktop/src/approval.rs:287::toast::expiry`, `:465::toast::ask_blocking`); single-slot `PENDING` (`crates/desktop/src/approval.rs:261::toast::PENDING`); user-cancel dismiss → `Declined`, failure → `Err(E_FAIL)` (`crates/desktop/src/approval.rs:482::toast::ask_blocking`).
- `settle()` mapping: `None → Unavailable`; `Unanswered|Declined → (Full if replaced.is_some() else Declined)`; `Allowed → hub.approve()` success `Accepted`, persistence failure `Cancelled` (`crates/desktop/src/server.rs:595::settle`).

### 4.6 Attempt limiting / rate limiting (desktop)

- `Hub::begin_pairing()` (called before nonce exchange, `crates/desktop/src/server.rs:530::pair`):
  - Fixed-window counter `(Instant, u32)`; if `elapsed >= 30s` the window resets to `(now, 0)`; if `count >= 5` → error `"pairing rate limited; try again shortly"`; else increment (`crates/desktop/src/pairing.rs:77::Hub::begin_pairing`).
  - The counter increments **before** acquiring the approval semaphore, so semaphore-rejected attempts still consume quota (`crates/desktop/src/pairing.rs:85::Hub::begin_pairing`).
  - Approval semaphore has exactly 1 permit (`crates/desktop/src/pairing.rs:65::Hub::new`); the permit (`_permit` in `pair()`) is held from before nonce exchange until `pair()` returns — i.e. through the full prompt+persist duration — serializing all pairing attempts globally (`crates/desktop/src/server.rs:530::pair`).
- No per-certificate, per-IP, or per-`DeviceId` limiting exists in assigned code; the quota is global and is consumed by any completed-TLS `PairRequest` with non-zero id, before any commitment check (`crates/desktop/src/server.rs:527::pair` precedes `:530::pair` only for the zero-id check).
- Rate-limited or semaphore-blocked attempts return `Err` from `pair()` with **no `PairResult` sent** (`crates/desktop/src/server.rs:530::pair` propagates before `:565`); the phone sees a dropped connection / read error, mapped generically (`crates/phone/src/pairing.rs:282::exchange`).
- Connection-level throttles (adjacent): accept loop refuses when `> 8` connections in the current 1 s window or `workers.len() >= 16` (`crates/desktop/src/server.rs:297::listen`); unvalidated remote addresses get `incoming.retry()` (`crates/desktop/src/server.rs:306::listen`); handshake completion timeout 5 s (`crates/desktop/src/server.rs:326::serve_incoming`); `Hub::register` caps at 16 registered connections (`crates/desktop/src/pairing.rs:99::Hub::register`).
- Phone side has no retry/backoff limit in assigned code: `Pairing` is one-shot per construction (`crates/phone/src/pairing.rs:124::Pairing`); re-attempts are the caller's decision.

### 4.7 Pairing URI / QR format

Rust type, verbatim (`crates/core/src/pairing_uri.rs:5::PairingUri`):

```rust
pub struct PairingUri {
    pub version: u8,
    pub ip: Ipv4Addr,
    pub port: u16,
    pub fingerprint: String,
    pub name: String,
    pub token: Option<String>,
}
```

- Canonical emitted form: `{PAIRING_URL_PREFIX}v={v}&ip={ip}&port={port}&fp={lowercase fp}&name={percent-encoded name}` plus `&t={lowercase token}` iff token present (`crates/core/src/pairing_uri.rs:20::PairingUri::format`); prefix is exactly `"https://omamic.m4marvin.com/pair#"` (`crates/core/src/pairing_uri.rs:3::PAIRING_URL_PREFIX`).
- Parser accepts bases `"https://omamic.m4marvin.com/pair"` or `"omamic://pair"` (case-insensitive, trailing `/` trimmed), params after `#` or `?` (`crates/core/src/pairing_uri.rs:70::parse`).
- Validation (both format and parse): `version == 1`; IPv4 not unspecified/multicast/broadcast; `port >= 1024`; fingerprint exactly 64 ASCII hex chars; name 1..=64 chars, no control chars; token if present exactly 32 ASCII hex chars (`crates/core/src/pairing_uri.rs:41::validate`, `:37::valid_ip`).
- Duplicate keys (`v/ip/port/fp/name/t`) are rejected (`crates/core/src/pairing_uri.rs:99::parse`); unknown keys are silently ignored (`crates/core/src/pairing_uri.rs:135::parse`).
- Percent-encoding: unreserved `[A-Za-z0-9-_.~]` pass through, all other bytes `%XX` uppercase hex (`crates/core/src/pairing_uri.rs:151::percent_encode`); decoding preserves `+` literally and rejects truncated/invalid escapes and non-UTF-8 (`crates/core/src/pairing_uri.rs:166::percent_decode`).
- Desktop generation: `PairingUri{version:1, ip:lan_ip, port:local_port, fingerprint:device_id, name:service_name, token:None}` (`crates/desktop/src/server.rs:214::listen`) — QR/manual payloads generated by the daemon **never carry a token**.
- Phone native exposure: `parse_pairing_uri` (UniFFI) parses via the Rust parser and returns `PairingTarget{ip, port, endpoint, fingerprint, name}` — the token field is dropped at this boundary (`crates/phone/src/pairing.rs:39::PairingTarget`, `:51::parse_pairing_uri`). `[DEAD CODE]` This native entry point has no caller in `android/app/src/main/java` (grep evidence); the Android app uses its own Kotlin parser (§4.8).
- `PairRequest.token` is always sent as `None` by the phone (`crates/phone/src/pairing.rs:279::exchange`) and discarded unread by the desktop (`token: _`, `crates/desktop/src/server.rs:522::pair`). The token therefore provides no session binding in any assigned flow.

### 4.8 Android pairing-URI parser parity (`PairingUri.kt`)

- Accepts the same two bases (lower-cased, trailing `/` trimmed) and `#`/`?` separator (`android/app/src/main/java/audio/omamic/PairingUri.kt:19::PairingUriParser.parse`).
- Divergence 1 — duplicates: Kotlin assigns `version/ip/port/fp/name` unconditionally per occurrence, so a duplicated key silently takes the **last** value (`android/app/src/main/java/audio/omamic/PairingUri.kt:40::PairingUriParser.parse`); the Rust parser rejects duplicates (`crates/core/src/pairing_uri.rs:99::parse`).
- Divergence 2 — `+` handling: name is decoded with `URLDecoder.decode(value, UTF_8)` (form semantics: `+` → space) (`android/app/src/main/java/audio/omamic/PairingUri.kt:47::PairingUriParser.parse`); the Rust decoder preserves `+` and round-trips `"C++PC"` (`crates/core/src/pairing_uri.rs:181::percent_decode`, test `:284::tests::pairing_uri_preserves_plus_in_name`). Desktop-generated URIs encode `+` as `%2B`, so generated QRs are unaffected; hand-pasted URIs with raw `+` decode differently per platform.
- Divergence 3 — token: the Kotlin `when` has no `"t"` branch, so `&t=...` is silently ignored and `ParsedPairingUri` has no token field (`android/app/src/main/java/audio/omamic/PairingUri.kt:6::ParsedPairingUri`, `:40::PairingUriParser.parse`); the Rust parser validates and carries it (§4.7).
- Divergence 4 — malformed params: a pair with `indexOf('=') <= 0` rejects the whole URI (`android/app/src/main/java/audio/omamic/PairingUri.kt:36::PairingUriParser.parse`), whereas Rust rejects only a pair with no `=` at all and ignores unknown keys including an empty key (`crates/core/src/pairing_uri.rs:97::parse`).
- Divergence 5 — name length units: Kotlin checks `computerName.length > 64` (UTF-16 code units) (`android/app/src/main/java/audio/omamic/PairingUri.kt:67::PairingUriParser.parse`); Rust checks `chars().count() > 64` (`crates/core/src/pairing_uri.rs:55::PairingUri::validate`). Astral-plane characters count 2 on Android, 1 in Rust.
- IPv4 validation: Kotlin requires 4 parts of 1–3 digits each `0..255`, then rejects `octets[0] == 0 || octets[0] >= 224` (`android/app/src/main/java/audio/omamic/PairingUri.kt:80::PairingUriParser.isValidIpv4`) — stricter than Rust's `is_unspecified` (exactly `0.0.0.0`) for `0.x.y.z` addresses, and it accepts leading zeros (`"001"` → 1). Fingerprint/port/version checks otherwise mirror Rust: `v == 1`, port `1024..65535` (Kotlin range check is two-sided, Rust's `validate` checks only `>= 1024` on an already-`u16` value), fingerprint 64 lower-case hex after lower-casing (`android/app/src/main/java/audio/omamic/PairingUri.kt:61::PairingUriParser.parse`).

### 4.9 Pairing entry points and address validation (phone)

- `Pairing::new(identity, address, expected, name, trusted)` rejects: unreachable address, non-empty `expected` that is not exactly 64 ASCII hex, empty/over-64-char `name`, empty phone cert/key (`crates/phone/src/pairing.rs:137::Pairing::new`).
- `reachable(address)`: IP not unspecified, not multicast, `port >= 1024` (`crates/phone/src/pairing.rs:63::reachable`). Note top-octet `>= 224` is **not** excluded here (only via `manual_endpoint`).
- `manual_endpoint(input)`: trims, splits optional `:port` (digits only, ≤10 digits), default port `PORT (47165)`; host must be exactly 4 decimal octets (≤3 digits each, digits only), first octet `!= 0` and `< 224`, then `reachable` re-check (`crates/phone/src/pairing.rs:70::manual_endpoint`). IPv6 literals and hostnames are rejected by construction (test-pinned, `crates/phone/src/pairing.rs:334::tests`).
- Cross-cited Android call sites that decide the `trusted`/`expected` arguments: discovery tap and QR scan construct `Computer` with the discovered/URI fingerprint (64 hex) and call `pair(computer)` whose default is `trusted = computer.fingerprint.length == 64` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:224::SessionViewModel.pair`, call site `ComputersScreen.kt:144`); `handlePairingUri` passes `trusted = true` explicitly (`SessionViewModel.kt:210`); manual-IP constructs `fingerprint = ""` (`ComputersScreen.kt:319`) → `trusted = false`, `expected = ""`. The persisted `trustedMode` preference is loaded and stored but never read by any `pair()` overload (grep evidence in `SessionViewModel.kt`: only assignments at `:73`, `:185`, `:340`).
- Cross-cited name bug: every Android `pair(...)` call passes `computer.name` as the pairing `name` argument (`SessionViewModel.kt:234`: `Pairing(identity, computer.endpoint, computer.fingerprint, computer.name, trusted)`), i.e. the **desktop's advertised name** (or the manually typed computer-name field, `ComputersScreen.kt:318`) is sent as `PairRequest.name` and shown on the desktop prompt as the requesting phone's name. No assigned Android code substitutes a phone device name.

### 4.10 Trust stores

#### Desktop (`identity.json`, single-file registry)

Serialized form, verbatim (`crates/desktop/src/identity.rs:14::Identity`):

```rust
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub registry_version: u8,
    pub certificate: Vec<u8>,
    pub private_key: Vec<u8>,
    pub trust: Trust,
    pub bind: std::net::SocketAddr,
}
```

- `Trust` is `{ phones: Vec<SavedPeer> }`, `SavedPeer{ certificate: Vec<u8>, name: String, last_seen: u64 }` (`crates/core/src/session.rs:38::Trust`, `:43::SavedPeer`). `deny_unknown_fields` on both desktop structs means any extra JSON key makes the file unloadable (`crates/desktop/src/identity.rs:15::Identity`, `crates/core/src/session.rs:39::Trust`).
- Location: `identity::directory()/identity.json`, where `directory()` is `%LOCALAPPDATA%\omamic` on Windows or `$XDG_STATE_HOME/omamic` / `~/.local/state/omamic` otherwise (`crates/desktop/src/identity.rs:23::directory`, `crates/desktop/src/platform.rs:7::directory` — cross-cited). Silence note: `claim()` creates the directory and `load_or_create` creates it on first generation (`crates/desktop/src/server.rs:143::claim`, `crates/desktop/src/identity.rs:93::load_or_create`).
- Permissions (Unix): directory forced `0o700` (`crates/desktop/src/platform.rs:81::create_directory`); file created via `private_options()` with mode `0o600` (`crates/desktop/src/platform.rs:90::private_options`); load **rejects** a file that is not a private regular file (`mode & 0o077 != 0`) or exceeds `2 * 32KiB` stored (`crates/desktop/src/identity.rs:78::load_or_create`, `crates/desktop/src/platform.rs:100::private_file`).
- At-rest protection: on Linux `protect/unprotect` are identity functions — the JSON (including the TLS private key in clear) relies solely on `0o600` file + `0o700` directory (`crates/desktop/src/platform.rs:171::protect`); on Windows the JSON is DPAPI-protected (user scope, `CRYPTPROTECT_UI_FORBIDDEN`) (`crates/desktop/src/platform.rs:179::protect`, `:187::crypt`).
- Write atomicity: `save` → serialize (reject `> 32KiB`, `crates/desktop/src/identity.rs:50::save_with_sync`) → `platform::protect` → `write_atomic` to a same-directory temp file `"{:016x}.new"` with `create_new`, `write_all`, `sync_all`, then `rename` (Unix) or `MoveFileExW(REPLACE_EXISTING|WRITE_THROUGH)` (Windows) (`crates/desktop/src/platform.rs:126::write_atomic`, `:142::replace`), then directory `sync_all` on Unix (no-op on Windows, which relies on write-through) (`crates/desktop/src/platform.rs:113::sync_parent`). Constants: `MAX_ENCODED = 32*1024`, `MAX_STORED = 2*MAX_ENCODED` (`crates/desktop/src/identity.rs:10::MAX_ENCODED`).
- Durability failure protocol: if the directory sync fails after the rename, `save` returns `DurabilityUncertain`; `Hub::persist` then sets the failed flag, replaces in-memory trust with `Trust::default()`, closes **all** registered connections with `close::STORAGE`, and returns the error (`crates/desktop/src/pairing.rs:219::Hub::persist`); the listen loop breaks on `hub.storage_failed()` with `"identity storage requires restart"` (`crates/desktop/src/server.rs:242::listen`). The renamed file on disk is **not** rolled back — a restart reloads the new trust.
- Concurrency: all mutations (approve/forget/touch) serialize on a 1-permit persistence semaphore and run in `spawn_blocking`, holding the identity lock only to clone-in and assign-out (`crates/desktop/src/pairing.rs:193::Hub::persist`); readers (`trusted()`, `trust()`) see either the old or the new trust, never a partial save (test-pinned `approvals_wait_for_the_save_in_progress`, `crates/desktop/src/pairing.rs:490::tests`).
- Single-instance lock: `agent.lock` file opened `0o600`, `try_lock()`; blocked lock ⇒ serving constructor returns `None`/`"omamic is already running"` (`crates/desktop/src/identity.rs:61::agent_lock`, `crates/desktop/src/server.rs:143::claim`). The lock file handle is held for process life inside `Claim` (`crates/desktop/src/server.rs:136::Claim`).
- `Trust` semantics: `contains` = exact byte equality; `approve` rejects empty/`>4096` cert or empty/`>64`-char name, no-ops if already present, and when full (16) requires `replace` to name an existing phone else `Code::Busy` (`crates/core/src/session.rs:52::Trust`); `touched` rewrites `last_seen` only if ≥ `TOUCH_INTERVAL = 86400s` elapsed (`crates/core/src/session.rs:36::TOUCH_INTERVAL`, `:101::Trust::touched`); `forget` retains all except exact cert (`crates/core/src/session.rs:95::Trust::forget`).
- Size headroom note (arithmetic, not a measurement): 16 phone certs stored as JSON byte-number arrays expand each DER byte to ~2–4 chars; at 32 KiB encoded cap the 16-phone ceiling and the size cap can collide for large certs, surfacing as `"identity registry is full"` (`crates/desktop/src/identity.rs:51::save_with_sync`) → pairing `PairOutcome::Cancelled` (`crates/desktop/src/server.rs:626::settle`). Exact DER sizes are rcgen-default-dependent `[UNVERIFIED / AMBIGUOUS]`.

#### Phone (`identity.gcm`, encrypted registry blob)

Serialized registry, verbatim (`crates/phone/src/identity.rs:54::Registry`):

```rust
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    registry_version: u8,
    certificate: Vec<u8>,
    private_key: Vec<u8>,
    desktop: Vec<u8>,
    endpoint: SocketAddr,
    known_desktops: Vec<Computer>,
}
// Computer { name: String, certificate: Vec<u8>, endpoint: SocketAddr }  (identity.rs:46)
```

- Caps: `MAX_STORED = 32000` bytes encoded (`crates/phone/src/identity.rs:8::MAX_STORED`), `MAX_COMPUTERS = 16` (`crates/phone/src/identity.rs:9::MAX_COMPUTERS`); `registry_version` must be `1` (`crates/phone/src/identity.rs:75::Registry::open`).
- Selection model: `desktop` holds the selected computer's cert bytes (empty = none selected); `endpoint` mirrors the selected computer's endpoint (`crates/phone/src/identity.rs:52::Registry` comment + `:89::Registry::selected`, `:166::registry_remember`).
- `registry_remember` dedupes by exact cert, rejects when already at 16 distinct computers, truncates name to 64 chars, pins + selects (`crates/phone/src/identity.rs:148::registry_remember`). Note it performs **no cert-length check** (desktop `Trust::approve` caps at 4096, §3.3); in practice the pairing path's `ProvisionalDesktopVerifier` already rejected `>4096` (`crates/core/src/transport.rs:199::ProvisionalDesktopVerifier::verify_server_cert`).
- `registry_forget(fingerprint)`: clears `desktop` iff the forgotten fingerprint is the selected one, retains all `known_desktops` except the match; **`endpoint` is left unchanged** (`crates/phone/src/identity.rs:185::registry_forget`).
- `registry_update_address`: returns `None` (no write) if fingerprint unknown or endpoint unchanged; else updates the stored endpoint and, if selected, the top-level `endpoint` (`crates/phone/src/identity.rs:198::registry_update_address`).
- Android wrapper (`IdentityStore.kt`): file is `AtomicFile(File(context.noBackupFilesDir, "identity.gcm"))` (`android/app/src/main/java/audio/omamic/IdentityStore.kt:37::IdentityStore`); crypto is `AES/GCM/NoPadding`, 128-bit tag, 12-byte IV prepended to ciphertext (`:49::IdentityStore.read`, `:114::MAX_STORED` — note the Kotlin cap is `32768`, vs the Rust registry cap `32000`); key is an AndroidKeyStore AES key alias `"omamic.identity"`, `PURPOSE_ENCRYPT|DECRYPT`, GCM, no padding, `setRandomizedEncryptionRequired(true)`, created lazily on first use (`:119::identityKey`). All operations serialize on a process-wide static `monitor` (`:33::IdentityStore.monitor`).
- Write path defect (see Issues): `write()` does `file.baseFile.writeBytes(cipher.iv + cipher.doFinal(registry))` directly (`android/app/src/main/java/audio/omamic/IdentityStore.kt:58::IdentityStore.write`) — it never uses `AtomicFile.startWrite()/finishWrite()`, performs no `fsync`, and truncates the live file in place.
- Read path: `read()` requires the file size `<= 32768` and `>= IV+tag+1`, decrypts, and lets any `require`/crypto exception propagate; `registry()` is `read() ?: registryCreate().also(::write)` — creation happens only when the file is **absent**, never on corruption (`android/app/src/main/java/audio/omamic/IdentityStore.kt:39::IdentityStore.read`, `:64::IdentityStore.registry`).
- Plaintext exposure boundary: the file comment claims plaintext is only read by the native engine, but `readRaw()` returns the decrypted registry bytes to Kotlin and the cross-cited ViewModel caches them in a `storedIdentity` field (`android/app/src/main/java/audio/omamic/IdentityStore.kt:67::IdentityStore.readRaw`, `SessionViewModel.kt:72`). (Comment-vs-code contradiction logged here per audit rules.)

### 4.11 Revocation (forget) end-to-end

Desktop-initiated (CLI ↔ daemon over local IPC):

- CLI sends JSON-line `Request::Forget(query)` / `ForgetAll` / `Devices` (`crates/desktop/src/devices.rs:13::Request`); `query` matches a phone by exact name **or** by the 8-char short ID (`crates/desktop/src/devices.rs:45::find`), ambiguity (multiple same-name phones) is an error directing the user to the ID (`crates/desktop/src/devices.rs:54::find`).
- Daemon-side handler (`handle`, `crates/desktop/src/devices.rs:184::handle`): resolves the cert, calls `hub.forget(&certificate).await`, replies `Forgot(name)`/`ForgotAll(names)`/`Error(msg)`; `ForgetAll` forgets sequentially in `hub.trust().phones` order and stops at the first error, returning `Error` while earlier phones are already forgotten (`crates/desktop/src/devices.rs:204::handle`).
- `Hub::forget` persists `Trust::forget` (atomic save, §4.10) and only on success calls `revoke(cert)`: closes every registered connection presenting that cert with `close::FORGOTTEN (0x21)` (`crates/core/src/protocol.rs:34::close::FORGOTTEN`), and if the audio lease owner matches, hands the lease to `None` and closes that connection too (`crates/desktop/src/pairing.rs:161::Hub::forget`, `:237::Hub::revoke`).
- Ongoing sessions are also re-authorized per request: `serve_phone` returns `Err("forgotten; pair again")` the moment `hub.trusted(cert)` goes false (`crates/desktop/src/server.rs:438::serve_phone`); `Hub::acquire` re-checks `contains` under the identity lock before publishing an owner (`crates/desktop/src/pairing.rs:281::Hub::acquire`).
- Offline path (no daemon socket): `change_saved` takes `agent_lock` (fails with `"omamic is starting; try again shortly"` if held), loads identity, mutates trust, saves atomically (`crates/desktop/src/devices.rs:158::change_saved`, `:136::forget_saved`, `:145::forget_all_saved`). `ask()` returns `None` only on `NotFound|ConnectionRefused` of the IPC socket, otherwise errors (`crates/desktop/src/devices.rs:242::connect` Linux branch, `:172::ask`).
- IPC transports: Linux Unix socket `$XDG_RUNTIME_DIR/omamic.sock` (fallback: state dir `omamic.sock`), peer UID must equal the daemon's `getuid()` or the connection is silently dropped (`crates/desktop/src/devices.rs:231::socket_path`, `:260::serve`); Windows named pipe `\\.\pipe\omamic-{SID}` with first-instance semantics, owner-SID check on connect, `reject_remote_clients(true)`, DACL `O:{sid}D:P(A;;GA;;;{sid})` (`crates/desktop/src/devices.rs:356::User::pipe`, `:403::User::owns`, `:424::Descriptor::private_to`, `:448::Descriptor::create`). Handler I/O is capped at 4096 input bytes via `reader.take(4096)` and the whole handler is wrapped in a 5 s timeout whose result is discarded (`crates/desktop/src/devices.rs:187::handle`, `:224::spawn_handler`).

Phone-initiated:

- Wire `Message::Unpair {}` from an established session → `hub.forget(cert).await?` then session ends `Ok` (`crates/desktop/src/server.rs:452::serve_phone`). The cert is taken from the TLS peer identity, not from the message payload.
- Local forget: `registry_forget` (§4.10) via `IdentityStore.forget` (`android/app/src/main/java/audio/omamic/IdentityStore.kt:99::IdentityStore.forget`). No network notification is sent by the phone on local forget in assigned code; the desktop learns only when the phone next connects and fails the `hub.trusted` gate (`crates/desktop/src/server.rs:359::serve_connection`), or never if the phone never reconnects.
- Desktop-initiated forget of an **offline** phone sends nothing (the phone cannot be reached); the phone's pin remains until its next connection attempt fails authorization, at which point the failure surfaces as `Code::Unauthorized` → `"pair again"` (`crates/desktop/src/server.rs:365::serve_connection`). No assigned code auto-clears the phone-side pin on `Unauthorized`.

### 4.12 Post-pairing acceptance gate (context for revocation)

- `serve_connection`: a `PairRequest` first-message always enters `pair()` (even for an already-trusted cert, `crates/desktop/src/server.rs:355::serve_connection`). Any other flow requires first message `GetState` **and** `hub.trusted(&cert)` (exact cert bytes, and not in failed-storage state: `crates/desktop/src/pairing.rs:114::Hub::trusted`), else `Code::Unauthorized` (`crates/desktop/src/server.rs:359::serve_connection`).
- `hub.touch(&cert)` records activity (24 h-throttled persist, §4.10) after the gate (`crates/desktop/src/server.rs:377::serve_connection`).

## 5. Identity

- Desktop generation: only when `identity.json` is absent — `rcgen::generate_simple_self_signed(["omamic.local"])`, `registry_version: 1`, empty `Trust`, bind `0.0.0.0:PORT(47165)`, then `save` (`crates/desktop/src/identity.rs:92::load_or_create`). Existing file: `private_file` + size checks, `unprotect`, JSON parse, `registry_version == 1` else hard error (`crates/desktop/src/identity.rs:75::load_or_create`). There is no migration, regeneration-on-corruption, expiry handling, or rotation function in any assigned file (full-text read; the only `generate_simple_self_signed` call sites are `crates/desktop/src/identity.rs:95` and `crates/phone/src/identity.rs:27`).
- Phone generation: `create_identity()` — same rcgen call, `desktop: []`, endpoint `0.0.0.0:47165` (`crates/phone/src/identity.rs:26::create_identity`, `:21::default_endpoint`); `registry_create()` wraps it as a version-1 registry with no known computers (`crates/phone/src/identity.rs:102::registry_create`). Invoked from Android only when `identity.gcm` is absent (§4.10).
- Rotation: **absent**. No key-rollover, cert-renewal, or fingerprint-change ceremony exists in the assigned files; the only way the desktop fingerprint changes is deleting `identity.json` (which also destroys all phone pins stored in the same file, §4.10) and the only way the phone identity changes is deleting `identity.gcm`.
- Identity-change detection (phone → desktop): expected-fingerprint mismatch after the pairing handshake → distinct `Failure::IdentityChanged` (`crates/phone/src/pairing.rs:266::exchange`); on the paired path, `PinnedDesktopVerifier` byte-mismatch fails the TLS handshake itself (`crates/core/src/transport.rs:274::PinnedDesktopVerifier::verify_server_cert`) — failure-kind surfacing of that handshake error lives outside the assigned files `[UNVERIFIED / AMBIGUOUS]`.
- Identity-change detection (desktop → phone): none beyond exact-cert trust lookup; a phone presenting a new cert is simply “an unpaired phone ({short-id})” in logs (`crates/desktop/src/pairing.rs:121::Hub::describe`) and must pair again.
- Phone host stub: `crates/phone/src/host.rs` is the no-audio-backend placeholder — `Device` is an empty enum, `open()` always returns `None`, `start()`/`info()` are unreachable `match *self {}` (`crates/phone/src/host.rs:7::Device`, `:13::Device::open`). Per its own header comment a real backend is a sibling module selected in `lib.rs` (`crates/phone/src/host.rs:1::host` — cross-reference unverified in this audit's file set). `[STUB]` for non-device/test targets only.

## 6. Test evidence (`crates/core/tests/secure_peers.rs` + in-file tests)

These tests pin transport/verifier invariants; the `listen` fixture inside `secure_peers.rs` is a **test double** (single-occupancy `Code::Busy`, `Session` bookkeeping), not the production `server.rs` authorizer — production permits up to 16 workers/connections and serializes via the audio lease instead (`crates/desktop/src/server.rs:302::listen`, `crates/desktop/src/pairing.rs:273::Hub::acquire`).

- Clock-skew tolerance: phone cert with `not_before = now + 2h` still handshakes (`crates/core/tests/secure_peers.rs:21::phone_clock_drift_does_not_break_the_handshake`); expired pinned desktop cert (`not_after = now - 1h`) still handshakes via the pinned verifier (`crates/core/tests/secure_peers.rs:40::expired_pinned_desktop_does_not_break_the_handshake`).
- Wrong-SAN provisional cert rejected even when expired (clock clamp must not bypass SAN): `crates/core/src/transport.rs:556::tests::provisional_verifier_rejects_expired_cert_with_wrong_san`.
- Oversized (4097-byte) phone cert rejected by `PhoneVerifier`: `crates/core/src/transport.rs:549::tests::phone_verifier_rejects_oversized_cert_over_4096_bytes`.
- Stranger (valid self-signed, unpinned) receives `Code::Unauthorized`; second concurrent trusted phone receives `Code::Busy` **in the fixture** (`crates/core/tests/secure_peers.rs:226::listen`, assertions `:340::exercise`, `:349::exercise`).
- `Control` poisoning after absurd length prefix does not replay (`crates/core/tests/secure_peers.rs:189::control_poisoned_after_bad_length_does_not_replay`); `read_with_timeout` caps a stalled record even after its first byte (`:171::control_read_with_timeout_caps_after_first_byte`).
- `MediaSender` burst of 5 frames without drops under the yield-on-full-slots rule (`crates/core/tests/secure_peers.rs:96::callback_burst_yields_to_transport_without_dropping_frames`).
- Desktop-side pairing commit-before-phone-confirm is enshrined by `a_computer_that_accepts_by_itself_is_not_pinned` (phone must still be in `Confirming` after desktop acceptance; desktop persistence already happened — the test only asserts phone state, `crates/phone/src/pairing.rs:475::tests`).
- Save-failure trust collapse: injected sync failure ⇒ `hub.failed()`, nobody trusted, `storage_failed` fires (`crates/desktop/src/pairing.rs:533::tests::a_save_that_may_be_lost_stops_trusting_every_phone`); identity file mode `0o600`, single-file directory after atomic save (`crates/desktop/src/identity.rs:115::tests::pairing_commit_is_private_and_durable`).

## Issues & Risks Found

- **[CRITICAL] Android pairing always runs in phone-side trusted mode, disabling SAS confirmation for discovered and QR computers** (`crates/phone/src/pairing.rs:312::exchange`)
  - **Severity:** CRITICAL
  - **What happens:** The phone skips the `Confirming{code}` human code-match step whenever `trusted == true` (`crates/phone/src/pairing.rs:312::exchange`). The cross-cited Android layer sets that flag from certificate-fingerprint shape alone: `pair(computer)` defaults to `trusted = computer.fingerprint.length == 64` (`android/app/src/main/java/audio/omamic/SessionViewModel.kt:224::SessionViewModel.pair`) and `handlePairingUri` passes `trusted = true` (`SessionViewModel.kt:210`). Every discovered computer has a 64-hex fingerprint by parser construction (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:290::NearbyDiscovery.parse`) and every QR target likewise (`android/app/src/main/java/audio/omamic/PairingUri.kt:64::PairingUriParser.parse`), so all tap-to-pair and scan-to-pair flows are “trusted”. The persisted trusted-mode preference is never consulted by these overloads (grep evidence, §4.9).
  - **Trigger / Impact:** A rogue LAN advertiser publishes `_omamic._udp` with its own certificate's fingerprint in the `id` TXT (`crates/desktop/src/discovery.rs:20::Publisher::try_new` shows the exact format anyone can copy). The user taps the entry; the phone's expected-fingerprint check passes trivially because `expected` **came from the attacker's own advertisement** (`crates/phone/src/pairing.rs:266::exchange`); the provisional verifier accepts the attacker's self-signed `omamic.local` cert (`crates/core/src/transport.rs:190::ProvisionalDesktopVerifier`); the fake desktop returns `PairResult::Accepted` and the phone pins the attacker certificate with no code comparison ever required (`crates/phone/src/pairing.rs:316::exchange`). The 6-digit code is computed and rendered in `Reviewing` but nothing gates pinning on the user comparing it.

- **[HIGH] Desktop durably pins the phone before the phone user confirms the code; no rollback exists** (`crates/desktop/src/server.rs:621::settle`)
  - **Severity:** HIGH
  - **What happens:** `settle()` calls `hub.approve()` which atomically persists the new trust (`crates/desktop/src/pairing.rs:150::Hub::approve`) **before** `pair()` writes `PairResult` (`crates/desktop/src/server.rs:564::pair`). The phone then enters `Confirming` and waits for a local human confirm with no timeout (`crates/phone/src/pairing.rs:313::exchange`). No protocol message exists for “phone rejected the code”; cancelling only closes the QUIC connection (`crates/phone/src/pairing.rs:244::pair`), which the desktop does not interpret as a pairing rollback (its `pair()` already returned success).
  - **Trigger / Impact:** Active MITM (two TLS legs) or a fake-desktop pairing where the desktop user clicks Allow but the phone user sees mismatched codes and cancels: the desktop permanently trusts the presented (attacker-controlled) phone certificate stored in `identity.json`, while the phone correctly declines to pin. The desktop-side trust remains until manually forgotten via `omamic devices` (§4.11).

- **[HIGH] Six-digit SAS is offline-grindable by an active MITM via desktop-nonce substitution** (`crates/core/src/session.rs:18::verification_code`)
  - **Severity:** HIGH
  - **What happens:** The code is `BE32(SHA256(domain || len-prefixed certs+nonces)[0..4]) % 1_000_000` (~20 bits, no stretching, `crates/core/src/session.rs:30::verification_code`). The phone's nonce is commitment-bound (`crates/core/src/session.rs:10::commitment`), but the desktop nonce is sent in cleartext (`PairNonce`, `crates/desktop/src/server.rs:644::exchange_nonces`) to whichever TLS peer the phone connected to. An attacker terminating the phone leg learns the phone commitment/nonce exchange, and on the desktop leg learns the real desktop nonce (hence the real expected code) — then grinds a replacement desktop nonce (~10^6 SHA-256 evaluations) until the phone-leg code equals the desktop-leg code before sending `PairNonce` to the phone.
  - **Trigger / Impact:** Attacker needs MITM position plus a desktop user willing to click Allow on the genuine desktop prompt (which displays the attacker's claimed name/IP). The human code comparison — the only MITM defence in the manual-IP flow where `expected == ""` (`crates/phone/src/pairing.rs:266::exchange`) — then passes on both screens. 6 digits with unauthenticated nonce choice does not stop a grinding relay.

- **[HIGH] USB transport path is dead code/stubs in the shipped Android app** (`android/app/src/main/java/audio/omamic/UsbMdns.kt:13::UsbMdns.resolve`)
  - **Severity:** HIGH
  - **What happens:** `UsbMdns.resolve` (tether-interface mDNS query, §2.2), `UsbRoutes.interfaces/subnets/prefer` (USB subnet detection and USB-first endpoint ordering, §2.1), and `IdentityStore.updateAddress` have no production callers (grep evidence, §2.3). The cross-cited event receiver feeds `usbLoop()` whose `followUsb()` is an empty stub, `onDiscovered()` is empty, the `reconnectDiscovery` browser is never started, and `reconnect_if_idle()` returns `false` (`SessionViewModel.kt:568`, `:564`, `:578`).
  - **Trigger / Impact:** Over USB tethering — where the file's own premise is that Android NSD may not browse the tether interface (`android/app/src/main/java/audio/omamic/UsbMdns.kt:11::UsbMdns`) — discovery and reconnect-after-IP-change have no working fallback: the app relies solely on NSD results and the stale saved endpoint. “USB preferred over Wi-Fi” (§2.1 `prefer`) never happens; endpoint choice is NSD order (§2.3). Any user-facing claim of USB-tether pairing/reconnect is not backed by executing code.

- **[HIGH] Windows QR-pairing window auto-approves any pairing requester for as long as it stays open** (`crates/desktop/src/server.rs:542::pair`)
  - **Severity:** HIGH
  - **What happens:** While `ui.qr_pairing_active()` is true, `pair()` sets `allowed = Some(Answer::Allowed)` without invoking `approval::approve` at all (`crates/desktop/src/server.rs:542::pair`) — no prompt, no code check on the desktop side, no check that the requester is the phone that scanned the QR (the QR `token` that could bind the session is never generated, sent, or verified, §4.7). The flag is set when the Windows pairing window opens (`crates/desktop/src/windows/pairing_window.rs:66::show_or_focus`) and cleared only on create-failure/window-destroy (`:141`, `:300`) — there is no expiry timer in `ui_state.rs` (`crates/desktop/src/ui_state.rs:149::UiState::set_qr_pairing_active` is a bare atomic store).
  - **Trigger / Impact:** User opens the pairing window to scan with their phone; any other LAN device that completes a QUIC handshake with any self-signed cert and sends `PairRequest` during that window is pinned immediately (subject only to the global 5/30 s quota). Combined with the phone-side trusted behaviour (Issues #1), a QR-window-open desktop can be silently paired by a third party. Linux is unaffected (no setter), which is itself a parity break (see §4.5).

- **[HIGH] Phone identity store writes are non-atomic and un-fsynced, corrupting the registry on interruption** (`android/app/src/main/java/audio/omamic/IdentityStore.kt:58::IdentityStore.write`)
  - **Severity:** HIGH
  - **What happens:** `write()` encrypts then calls `file.baseFile.writeBytes(cipher.iv + cipher.doFinal(registry))` (`android/app/src/main/java/audio/omamic/IdentityStore.kt:61::IdentityStore.write`), bypassing `AtomicFile`'s `startWrite/finishWrite` backup-and-rename protocol entirely and performing no flush/sync. `read()` then enforces size bounds and GCM authentication, throwing on any truncation/corruption (`android/app/src/main/java/audio/omamic/IdentityStore.kt:39::IdentityStore.read`); `registry()` recovers by creating a fresh identity **only if the file is absent** (`:64::IdentityStore.registry`), so a truncated-but-present file throws forever.
  - **Trigger / Impact:** Process death, crash, or power loss mid-`writeBytes` (every pair/select/forget/address-update goes through it, `:73`–`:105`) leaves a torn `identity.gcm`. All subsequent registry operations fail; the phone's cryptographic identity and all desktop pins are unrecoverable without clearing app data. The desktop store by contrast is rename-atomic + double-fsynced (§4.10).

- **[MEDIUM] Pairing quota can be burned by unauthenticated requesters to lock out legitimate pairing (global 5/30 s + 1-prompt semaphore)** (`crates/desktop/src/pairing.rs:77::Hub::begin_pairing`)
  - **Severity:** MEDIUM
  - **What happens:** `begin_pairing` increments a single global counter before the semaphore try-acquire (`crates/desktop/src/pairing.rs:85::Hub::begin_pairing`); `PhoneVerifier` accepts any self-signed phone cert at TLS layer (`crates/core/src/transport.rs:116::PhoneVerifier`), so five `PairRequest`s with non-zero random ids (zero-id is the only pre-check, `crates/desktop/src/server.rs:527::pair`) exhaust the window. One in-flight prompt additionally holds the sole approval permit for up to 60 s (`crates/desktop/src/server.rs:530::pair`, `crates/core/src/protocol.rs:14::APPROVAL_WINDOW`).
  - **Trigger / Impact:** Any LAN host can indefinitely deny pairing to the legitimate phone by re-issuing five requests per 30 s window (or one request timed to occupy the prompt). Rate-limited victims receive no `PairResult` — just a closed connection (`crates/desktop/src/server.rs:530::pair` errors before `:565`) — so the failure is indistinguishable from a network error on the phone.

- **[MEDIUM] QR/manual endpoint and mDNS advertisement go stale on IP change; resume-failure leaves stale discovery** (`crates/desktop/src/server.rs:213::listen`)
  - **Severity:** MEDIUM
  - **What happens:** The pairing URI IP is computed once via `detect_lan_ipv4()` (UDP-connect trick to `1.1.1.1:80`, fallback `127.0.0.1`, `crates/desktop/src/server.rs:582::detect_lan_ipv4`) and written to UI state once (`crates/desktop/src/server.rs:222::listen`); the `Publisher` is created once (`crates/desktop/src/server.rs:230::listen`). The only refresh is suspend/resume, and only when the QUIC rebind succeeds (`crates/desktop/src/server.rs:276::listen`); DHCP renewal, Wi-Fi network switch, or interface up/down without suspend triggers no recomputation or re-registration in assigned code.
  - **Trigger / Impact:** After the desktop's LAN address changes, scanned QRs and typed endpoints point at the old (or `127.0.0.1`) address until daemon restart or a suspend/resume cycle; mDNS address freshness depends on unverified mdns-sd `enable_addr_auto` behaviour `[UNVERIFIED / AMBIGUOUS]` (§1.1). On multi-homed hosts (VPN, Docker bridges, dual NICs) the `1.1.1.1` default-route heuristic can also select an interface the phone cannot reach at all.

- **[MEDIUM] Desktop defaults to IPv4-only bind while Android advertises IPv6 endpoints that cannot connect** (`crates/desktop/src/identity.rs:101::load_or_create`)
  - **Severity:** MEDIUM
  - **What happens:** Fresh identities bind `Ipv4Addr::UNSPECIFIED:47165` persisted in `identity.json` (`crates/desktop/src/identity.rs:101::load_or_create`); `endpoint()` binds exactly that `SocketAddr` (`crates/core/src/transport.rs:29::endpoint`). Android `parse` nonetheless retains IPv6 addresses (sorted after IPv4, capped at 16 endpoints, `android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:300::NearbyDiscovery.parse`), and the pairing client adapts its own bind family to the target (`crates/phone/src/pairing.rs:228::pair`) — but no IPv6 listener exists to answer on an IPv6-only path. IPv6 zone rendering uses the numeric `scopeId` (`NearbyDiscovery.kt:304`), whose resolvability as a zone identifier is `[UNVERIFIED / AMBIGUOUS]` from these files.
  - **Trigger / Impact:** On IPv6-only or IPv6-preferred LANs, discovered candidates include unreachable `[v6]:47165` endpoints; if such an endpoint is selected (e.g. only v6 survived filtering, §1.3), pairing/connect fails with no fallback to a v4 address in assigned code. `detect_lan_ipv4` ( §1.4) likewise can never produce a v6 QR endpoint.

- **[MEDIUM] Pairing prompt shows the desktop's own advertised name as the phone's name (Android wiring)** (`crates/phone/src/pairing.rs:275::exchange`)
  - **Severity:** MEDIUM
  - **What happens:** The phone sends its `name` parameter verbatim in `PairRequest.name` (`crates/phone/src/pairing.rs:275::exchange`); the desktop renders it in the approval question `Allow “{name}” ({address}) to connect?` (`crates/desktop/src/approval.rs:16::Request::question`) and stores it as the `SavedPeer.name` (`crates/core/src/session.rs:87::Trust::approve`). The cross-cited Android layer passes `computer.name` — the **computer's** discovered/URI/manual name — as this parameter on every path (`SessionViewModel.kt:234`, `ComputersScreen.kt:318`). The desktop prompt's `replaces` text (§4.5) likewise refers to phones only by this stored string.
  - **Trigger / Impact:** Legitimate prompts read as if the desktop is asking permission for itself, undermining the user's ability to recognize which phone is asking; a malicious requester can claim any string (e.g. a family member's phone name) and the prompt will present it as fact, aiding approval social-engineering. Phone identity on the desktop is the certificate bytes; the displayed name carries no authenticity in any assigned code path.

- **[MEDIUM] Replacement-slot negotiation races trust mutations during the 60 s prompt** (`crates/desktop/src/server.rs:536::pair`)
  - **Severity:** MEDIUM
  - **What happens:** `replaces` (the least-recent phone cert) is snapshotted before the prompt (`crates/desktop/src/server.rs:536::pair`) and passed to `settle`→`hub.approve(cert, name, replaced)` after up to 60 s (`crates/desktop/src/server.rs:563::pair`). During that window the store can change via the devices IPC (§4.11: `Hub::approve/forget` take only the persistence semaphore, not the approval permit). `Trust::approve` then either forgets a phone the user was not shown as the victim, or fails `Code::Busy` if the named replacement vanished (`crates/core/src/session.rs:79::Trust::approve`), surfacing to the phone as `PairOutcome::Cancelled` (`crates/desktop/src/server.rs:626::settle`). Separately, `settle` maps any Declined/Unanswered while `replaced.is_some()` to `PairOutcome::Full` rather than `Declined` (`crates/desktop/src/server.rs:603::settle`), misreporting an explicit refusal.
  - **Trigger / Impact:** User approves a pairing at a full 16-phone store after someone forgets a phone mid-prompt: approval forgets the wrong (stale-snapshot) phone. Or user explicitly denies, but the phone is told the store is “Full” — wrong recovery guidance. Requires a concurrent devices-CLI mutation; impact is wrong-phone revocation or misleading outcome, bounded by the single-prompt semaphore.

- **[MEDIUM] Kotlin pairing-URI parser diverges from the Rust parser (duplicates, `+`, token, malformed params)** (`android/app/src/main/java/audio/omamic/PairingUri.kt:40::PairingUriParser.parse`)
  - **Severity:** MEDIUM
  - **What happens:** Detail in §4.8: duplicate keys last-wins instead of rejection; `URLDecoder` form-decoding turns raw `+` into space; `&t=` token silently ignored (no field); empty-key/no-`=` handling inverted vs Rust; name-length counted in UTF-16 units vs Rust chars. The native Rust parser that matches desktop semantics (`crates/phone/src/pairing.rs:51::parse_pairing_uri`) has no Android caller.
  - **Trigger / Impact:** Hand-pasted or third-party-generated pairing URIs can parse to a different name (or be accepted when Rust would reject) on Android vs desktop/native paths; a URI with duplicate `fp` parameters pins whichever fingerprint appears last, defeating duplicate-tamper detection the Rust tests explicitly pin (`crates/core/src/pairing_uri.rs:268::tests::pairing_uri_rejects_duplicate_keys`). Generated desktop QRs are unaffected (canonical encoding, §4.7).

- **[LOW] Pairing-URI `token` and `PairRequest.token` are dead protocol surface end-to-end** (`crates/phone/src/pairing.rs:279::exchange`)
  - **Severity:** LOW
  - **What happens:** The desktop always generates `token: None` (`crates/desktop/src/server.rs:220::listen`); the Rust phone `PairingTarget` drops the token (`crates/phone/src/pairing.rs:51::parse_pairing_uri`); the Kotlin parser ignores `t=` (§4.8); the phone always sends `token: None` (`crates/phone/src/pairing.rs:279::exchange`); the desktop discards it (`token: _`, `crates/desktop/src/server.rs:522::pair`). Validation machinery for 32-hex tokens exists (`crates/core/src/pairing_uri.rs:60::validate`) but binds nothing.
  - **Trigger / Impact:** No current exploit — the risk is forward-looking: any future “QR scan proves proximity” reasoning built on this field would be vacuous, and the QR-window auto-approve (Issues #5) cannot be narrowed to the scanning phone with the present plumbing.

- **[LOW] Android discovery has no staleness expiry; dead publishers linger until NSD reports loss** (`android/app/src/main/java/audio/omamic/NearbyDiscovery.kt:127::NearbyDiscovery.onServiceLost`)
  - **Severity:** LOW
  - **What happens:** Entries are removed only on `onServiceLost`/callback-loss/failed-parse/clear (§1.2); there is no TTL or re-resolve cadence in the file. A desktop killed without mDNS goodbye (crash, power loss — `Publisher::drop` shutdown only runs on clean drop, `crates/desktop/src/discovery.rs:42::Publisher::drop`) leaves its entry published indefinitely for that browse session. The `found.size >= 64` cap (`NearbyDiscovery.kt:114`) additionally drops late-arriving legitimate computers silently.
  - **Trigger / Impact:** Stale computer cards that fail on tap; in dense LANs the 64-service cap can hide the real desktop. Impact is availability/UX, not trust (fingerprint pinning still gates the connection).

- **[LOW] `ForgetAll` reports total failure after partially forgetting phones** (`crates/desktop/src/devices.rs:204::handle`)
  - **Severity:** LOW
  - **What happens:** The handler forgets sequentially and returns `Error` at the first persistence failure (`crates/desktop/src/devices.rs:208::handle`), discarding the already-forgotten names; the CLI prints only the error (`crates/desktop/src/devices.rs:103::forget_all`).
  - **Trigger / Impact:** A mid-loop storage failure leaves a partially-revoked store while the user is told nothing was forgotten; retry is safe (idempotent) but the reported state is wrong.

- **[LOW] `IdentityStore` logs registry sizes to stdout/logcat on remember/saved paths** (`android/app/src/main/java/audio/omamic/IdentityStore.kt:76::IdentityStore.remember`)
  - **Severity:** LOW
  - **What happens:** `println("REMEMBER result saved=" + ...)` and `println("SAVED raw len=" + ...)` execute on production paths (`android/app/src/main/java/audio/omamic/IdentityStore.kt:76::IdentityStore.remember`, `:85::IdentityStore.saved`), leaking saved-computer counts and registry byte lengths to logcat. No key material is printed.
  - **Trigger / Impact:** Minor information disclosure to anything able to read app log output; also indicates debug code shipped in the identity path.

- **[LOW] `UsbTether.open` misreports fallback-screen success as failure; USB invisibility below API 33** (`android/app/src/main/java/audio/omamic/UsbTether.kt:32::UsbTether.open`)
  - **Severity:** LOW
  - **What happens:** Fallback intents are attempted but their boolean result is discarded and `false` returned (`android/app/src/main/java/audio/omamic/UsbTether.kt:33::UsbTether.open`). Independently, `rememberLocalNetworkAvailable` only counts `TRANSPORT_USB` on API >= 33 and starts optimistically at `true` (`android/app/src/main/java/audio/omamic/Connectivity.kt:23::rememberLocalNetworkAvailable`).
  - **Trigger / Impact:** Callers steering the user to tether settings get a false “could not open” even when a settings screen did open; pre-Android-13 USB-tether users are told no local network is available. Cosmetic/UX severity given USB discovery itself is dead (Issues #4).

### Items explicitly verified NOT defective (to bound the hunt)

- Pinned-client verification is byte-exact with mandatory empty chain (`crates/core/src/transport.rs:274::PinnedDesktopVerifier::verify_server_cert`); expired pinned certs connecting is intentional and test-pinned (§6).
- Desktop persistence is atomic + fsynced with a fail-closed `DurabilityUncertain` protocol (§4.10); in-memory trust is replaced only after a successful save (`crates/desktop/src/pairing.rs:229::Hub::persist`).
- Revocation closes live connections and re-checks trust per request (§4.11); `Hub::acquire`/`Hub::revoke` lock ordering (identity → lease) shows no cycle in assigned code.
- Phone `expect`/`unwrap` sites on network paths are constant-input or internally guarded (`crates/core/src/transport.rs:84`, `:404`, `:537`); desktop `lock().unwrap()` sites (`crates/desktop/src/server.rs:211`, `crates/desktop/src/pairing.rs:78`) panic only after a prior panic poisoned the mutex, which the engine thread's `FailureCallback` converts to shutdown (`crates/desktop/src/server.rs:113::FailureCallback`) — cascading-panic risk exists but no primary panic trigger was found in assigned network/crypto code. `UsbMdns.address` parser throws internally but is fully `runCatching`-contained (`android/app/src/main/java/audio/omamic/UsbMdns.kt:90::UsbMdns.address`).
- Fingerprint/code comparisons operate on public values (certificates, hashes); no secret-dependent comparison was found in assigned code (§3.6).
