# Omarchy & Hyprland Integration

`omamic` runs as a PipeWire-native user daemon with `systemd` `Type=notify` readiness and a zero-polling NDJSON status stream (`omamic status --json --watch`).

## 1. User Service (`systemd`)

Enable and start the user daemon:

```bash
systemctl --user enable --now omamic.service
omamic doctor
```

If you installed the standalone binary to `~/.local/bin/omamic`, copy [`packaging/linux/omamic.service`](../../packaging/linux/omamic.service) to `~/.config/systemd/user/omamic.service` and run `systemctl --user daemon-reload`.

## 2. Firewall (LAN & mDNS)

Allow `omamic` QUIC audio (`47165/udp`) and mDNS discovery (`5353/udp`) on your local network:

```bash
# UFW (Omarchy default)
sudo ufw allow 47165/udp comment 'omamic audio'
sudo ufw allow 5353/udp comment 'omamic mDNS'

# firewalld
sudo firewall-cmd --permanent --add-port=47165/udp --add-service=mdns
sudo firewall-cmd --reload
```

## 3. Waybar Custom Module (Zero Polling)

Add `custom/omamic` to `~/.config/waybar/config.jsonc` (`omamic status --json --watch` blocks on daemon events and emits one JSON line per state change):

```jsonc
"custom/omamic": {
  "exec": "omamic status --json --watch | jq --unbuffered -c '{text: (if .state == \"duplex\" then \"󰍬 󰓃\" elif .state == \"mic_live\" then \"󰍬\" elif .state == \"mic_muted\" then \"󰍭\" elif .state == \"pc_listening\" then \"󰓃\" else \"\" end), class: .state, tooltip: (\"omamic: \" + .state + (if .peer then \" (\" + .peer + \")\" else \"\" end))}'",
  "return-type": "json",
  "restart-interval": 5,
  "on-click": "omamic mute --toggle"
}
```

## 4. Quickshell Bar Badge (`osaka-jade`, Zero Polling)

Drop-in `Process` + `SplitParser` component for an Omarchy Quickshell bar module:

```qml
import QtQuick
import Quickshell.Io

Item {
    id: root
    property string stateName: "offline"
    property string peerName: ""
    visible: stateName !== "offline" && stateName !== "idle"
    implicitWidth: badge.implicitWidth + 14
    implicitHeight: 24

    readonly property color badgeColor: ({
        duplex: "#549e6a",       // osaka-jade green
        mic_live: "#75b984",     // osaka-jade bright jade
        pc_listening: "#68a89d", // osaka-jade teal
        mic_muted: "#d27e6c",    // osaka-jade coral
        idle: "#71837b"
    })[stateName] ?? "#71837b"

    Process {
        command: ["omamic", "status", "--json", "--watch"]
        running: true
        stdout: SplitParser {
            onRead: line => {
                try {
                    const data = JSON.parse(line);
                    root.stateName = data.state ?? "offline";
                    root.peerName = data.peer ?? "";
                } catch (_) {}
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        radius: 6
        color: Qt.rgba(root.badgeColor.r, root.badgeColor.g, root.badgeColor.b, 0.18)
        border.color: root.badgeColor
        border.width: 1

        Text {
            id: badge
            anchors.centerIn: parent
            color: root.badgeColor
            font.pixelSize: 12
            text: ({
                duplex: "󰍬 󰓃",
                mic_live: "󰍬",
                mic_muted: "󰍭",
                pc_listening: "󰓃",
                idle: "󰍬"
            })[root.stateName] ?? ""
        }
    }
}
```
