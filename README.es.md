<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://resume.m4marvin.com/banner-dark.svg?v=2">
  <img alt="omamic" src="https://resume.m4marvin.com/banner-light.svg?v=2" width="100%">
</picture>

[English](README.md) | Español | [Sitio web](https://omamic.m4marvin.com)

omamic convierte tu teléfono Android en un micrófono nativo de Linux por Wi-Fi o USB.

Omarchy corre en cualquier máquina, pero no todo escritorio tiene micrófono—y la mayoría de los micrófonos de laptops que no son Mac suenan fatal. Si quieres dictado con IA (Superwhisper, Voxtype, Hex) o llamadas limpias sin comprar un micrófono externo, usa el teléfono que ya tienes en el bolsillo.

<table align="center">
  <tr>
    <th>Inicio</th>
    <th>Ajustes</th>
  </tr>
  <tr>
    <td><img src="https://resume.m4marvin.com/home.png" width="300" alt="Pantalla de inicio con el micrófono y Escuchar activados"></td>
    <td><img src="https://resume.m4marvin.com/settings.png" width="300" alt="Ajustes con supresión de ruido RNNoise y procesamiento de voz"></td>
  </tr>
</table>

omamic todavía es joven y seguramente te vas a topar con errores, sobre todo en Windows. Si pasa, [abre un issue](https://git.m4marvin.com/m4marvin/omamic/issues) (en español está bien).

## Instalación

### Linux

Necesitas PipeWire 1.0 o más reciente, o PulseAudio.

En Omarchy o Arch:

```sh
echo -e '\n[omamic]\nServer = https://files.m4marvin.com/repo/x86_64\nSigLevel = Optional TrustAll' | sudo tee -a /etc/pacman.conf
sudo pacman -Sy omamic-bin
systemctl --user enable --now omamic
```

En cualquier otro lado:

```sh
curl -fsSL https://github.com/M4Marvin/omamic/releases/latest/download/install.sh | sh
```

El script instala omamic en `~/.local` y lo arranca cuando inicias sesión. No necesita root.

¿Instalas con un agente de IA? Pásale la [guía para agentes](https://raw.githubusercontent.com/M4Marvin/omamic/main/docs/agents-install.md).

Si prefieres un paquete, hay `.deb` y `.rpm` en la [página de releases](https://github.com/M4Marvin/omamic/releases). Después de instalarlo, arranca el servicio una vez:

```sh
systemctl --user enable --now omamic
```

En NixOS, el flake de este repo trae un módulo: `services.omamic.enable = true`.

### Windows

Ejecuta el instalador de la [página de releases](https://github.com/M4Marvin/omamic/releases). Para usar el teléfono como micrófono también necesitas [VB-CABLE](https://vb-audio.com/Cable/). Escuchar la PC en el teléfono funciona sin él.

### Android

Instala el APK de la [página de releases](https://github.com/M4Marvin/omamic/releases).

## Uso

1. Conecta el teléfono y la computadora a la misma red.
2. Abre omamic en el teléfono y toca tu computadora.
3. En la computadora, haz clic en Allow.

Mientras se vinculan, las dos pantallas muestran el mismo código de seis dígitos. Acepta solo si coinciden. Después de la primera vez, el teléfono se reconecta solo.

En Discord, Zoom o lo que uses para llamadas, elige **omamic Microphone** (Linux) o **CABLE Output** (Windows) como micrófono.

Si el teléfono no ve la computadora, prueba con **Vincular por dirección IP** y revisa que el firewall deje pasar el puerto UDP 47165 y mDNS (UDP 5353). El anclaje USB también funciona. Hay más ayuda en la [guía de solución de problemas](docs/troubleshooting.es.md).

Con el micrófono activado, la PC también oye lo que suene por el altavoz del teléfono. Con audífonos no pasa. Sin ellos, el modo de grabación **Llamadas y reuniones** en Ajustes usa la cancelación de eco del teléfono si la tiene, y Android trata tu voz como en una llamada.

Para ver o quitar teléfonos vinculados desde la computadora, usa `omamic devices` o `omamic forget NOMBRE` (`omamic forget --all` quita todos). Si algo falla, `omamic doctor` revisa el servicio, el servidor de sonido, el firewall y el descubrimiento en un solo comando.

## Compilar

Necesitas Rust (la versión está fijada en `rust-toolchain.toml`). En Linux también hacen falta los headers de PipeWire y PulseAudio, `pkg-config` y `libclang`. Con Nix, `nix develop` te da todo.

```sh
packaging/fetch-model.sh target/model    # modelo de DeepFilterNet, para los tests
export OMAMIC_DATA_DIR=$PWD/target/model   # nix develop lo configura por ti
cargo build --release -p omamic
cargo test -p omamic-core -p omamic
```

La app de Android está en `android/`. Necesita JDK 17, el SDK y el NDK de Android, y `cargo-ndk`. `nix develop .#android` los configura.

```sh
android/gradlew -p android :app:assembleFossDebug   # sin anuncios ni librerías propietarias
android/gradlew -p android :app:assemblePlayDebug   # versión de Google Play, con anuncios de prueba de Google
```

## Apoyo

Hago omamic en mi tiempo libre. Reportar errores o contarme cómo funciona en tu dispositivo ayuda igual.

## Licencia

GPL-3.0-or-later, con un permiso adicional para enlazar el SDK de Google Mobile Ads en la versión de Google Play. Ver [LICENSE](LICENSE), [LICENSE-EXCEPTION](LICENSE-EXCEPTION) y [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

También: [política de privacidad](PRIVACY.md), [reportar una vulnerabilidad](SECURITY.md), [cómo contribuir](CONTRIBUTING.md) (en inglés).
