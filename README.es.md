<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://resume.m4marvin.com/banner-dark.svg?v=2">
  <img alt="omamic" src="https://resume.m4marvin.com/banner-light.svg?v=2" width="100%">
</picture>

[English](README.md) · [Sitio web](https://omamic.m4marvin.com)

Este repositorio está en:

- [https://git.m4marvin.com/m4marvin/omamic](https://git.m4marvin.com/m4marvin/omamic) (canónico)
- https://github.com/M4Marvin/omamic (espejo)

omamic convierte tu teléfono en un dispositivo de audio inalámbrico para tu
computadora: un micrófono de estudio y un monitor, por Wi-Fi o USB.

El mejor micrófono que tienes ya está en tu bolsillo. omamic lo conecta a tu
computadora y lo limpia en el camino, así tienes voz de calidad de estudio sin
comprar un micrófono de estudio. Y funciona en ambos sentidos: el audio de la
computadora vuelve al teléfono, así el teléfono es la interfaz del sonido que
sale y del que entra. Un dispositivo, una conexión.

- **Sonido de estudio:** supresión de ruido en tiempo real (DeepFilterNet3 /
  RNNoise) y EQ/filtros integrados en el dispositivo, como un buen micrófono
  físico trae su propio procesamiento.
- **Ambas direcciones:** tu voz va a la computadora; el audio de la computadora
  vuelve al teléfono (escucha en retorno).
- **Solo local:** QUIC/TLS cifrado por Wi-Fi o USB. Sin nube, sin cuentas, sin
  telemetría.
- **Micrófono nativo en PipeWire:** aparece como **omamic Microphone** y
  funciona directo con herramientas de dictado, navegadores y Discord.
- **El teléfono es la interfaz:** la computadora corre un pequeño servicio en
  segundo plano llamado `omamic`. La app del teléfono lo encuentra y se conecta.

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

> **Versión temprana:** el audio central y el soporte de Omarchy/Arch funcionan
> bien, pero espera detalles toscos, más en Windows. Si algo falla, corre
> `omamic doctor` y por favor [abre un issue](https://git.m4marvin.com/m4marvin/omamic/issues).

## Instalación

### Linux

Necesitas PipeWire 1.0 o más nuevo, o PulseAudio.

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

El script instala omamic en `~/.local` y lo arranca cuando inicias sesión. No
necesita root.

Si prefieres un paquete, hay archivos `.deb` y `.rpm` en la
[página de releases](https://github.com/M4Marvin/omamic/releases). Después de
instalar uno, arranca el servicio una vez:

```sh
systemctl --user enable --now omamic
```

En NixOS, el flake de este repo tiene un módulo: `services.omamic.enable = true`.

### Windows

Ejecuta el instalador de la [página de releases](https://github.com/M4Marvin/omamic/releases). Para usar el teléfono como micrófono también necesitas [VB-CABLE](https://vb-audio.com/Cable/). Escuchar la PC en el teléfono funciona sin él.

### Android

Instala el APK de la [página de releases](https://github.com/M4Marvin/omamic/releases).

## Uso

1. Pon el teléfono y la computadora en la misma red.
2. Abre omamic en el teléfono y toca tu computadora.
3. Haz clic en Allow (permitir) en la computadora.

Ambas pantallas muestran el mismo código de seis dígitos durante el
emparejamiento. Solo permítelo si coinciden. Después de la primera vez, el
teléfono se reconecta solo.

En Discord, Zoom o lo que uses para llamar, elige **omamic Microphone** (Linux)
o **CABLE Output** (Windows) como micrófono.

Si el teléfono no ve la computadora, prueba **Vincular por dirección IP** y
revisa que el firewall deje pasar el puerto UDP 47165 y mDNS (UDP 5353). El
anclaje USB también funciona.

Con el micrófono activado, la PC también oye lo que sale del altavoz del
teléfono. Los auriculares lo arreglan. Sin ellos, el modo de grabación
**Llamadas y reuniones** en Ajustes usa la cancelación de eco del teléfono si
la tiene, lo que hace que Android trate tu voz como una llamada.

Para ver o quitar teléfonos emparejados desde la computadora, corre
`omamic devices` o `omamic forget NOMBRE` (`omamic forget --all` quita todos).
Si algo falla, `omamic doctor` revisa el servicio, el servidor de sonido, el
firewall y el descubrimiento en un solo comando y muestra soluciones.

## Compilar

Necesitas Rust (la versión está fijada en `rust-toolchain.toml`). En Linux
también necesitas los headers de PipeWire y PulseAudio, `pkg-config` y
`libclang`. Con Nix, `nix develop` te da todo.

O corre `mise install`: instala la toolchain fijada y
[Mr. Boxington](https://mr-boxington.jdx.dev), que cachea las compilaciones de
Cargo. Usa `mise exec -- cargo ...`, o `mise activate` en tu shell para que el
`cargo` normal pase por el cache.

```sh
packaging/fetch-model.sh target/model    # modelo DeepFilterNet, para tests
export OMAMIC_DATA_DIR=$PWD/target/model   # nix develop lo fija por ti
cargo build --release -p omamic
cargo test -p omamic-core -p omamic
```

La app de Android vive en `android/`. Necesita JDK 17, el SDK y NDK de
Android, y `cargo-ndk`. `nix develop .#android` los prepara.

```sh
android/gradlew -p android :app:assembleFossDebug   # sin anuncios ni librerías propietarias
android/gradlew -p android :app:assemblePlayDebug   # versión Google Play, muestra anuncios de prueba de Google
```

## Soporte

Trabajo en omamic en mi tiempo libre. Reportes de bugs y resultados desde tu
dispositivo ayudan igual.

## Licencia

GPL-3.0-or-later, con un permiso extra para enlazar el Google Mobile Ads SDK en
la versión de Google Play. Ver [LICENSE](LICENSE),
[LICENSE-EXCEPTION](LICENSE-EXCEPTION) y [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

También: [política de privacidad](PRIVACY.md), [reportar una
vulnerabilidad](SECURITY.md), [contribuir](CONTRIBUTING.md) y la
[visión](docs/vision.md) detrás del proyecto.
