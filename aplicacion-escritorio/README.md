# Fast Aria2 Streamer

Navegador multimedia de escritorio para Windows 10 y 11 x64. La aplicación usa WebView2 para navegar y puede descargar videos directos por segmentos mientras se reproducen.

## Instalación y uso

1. Ejecuta el instalador NSIS y abre **Fast Aria2 Streamer** desde el menú Inicio. El instalador incluye Aria2 y obtiene el runtime de WebView2 si el equipo lo necesita.
2. Escribe una dirección en la barra del navegador. La aceleración y AdGuard están activados de forma predeterminada.
3. En videos directos, consulta **Estadísticas** para ver velocidad, conexiones, búfer disponible y cuánto del video está en caché. Si el video cabe en la caché configurada, la descarga continúa aunque esté pausado. Los videos de mayor tamaño se precargan cerca de la posición actual. Cuando el sitio no admite la aceleración, el reproductor conserva su flujo habitual.
4. Usa **Configuración** para ajustar el motor, la caché, la página de inicio, el bloqueo de anuncios y ventanas emergentes y el tema. El escudo muestra si AdGuard está activo.
5. Para actualizar desde una versión anterior, cierra la aplicación y ejecuta el instalador nuevo. La actualización utiliza el mismo perfil WebView2 y conserva las preferencias y sesiones.

La instalación es por usuario. La aplicación guarda el perfil WebView2 en el almacenamiento local del usuario. El panel **Descargas** muestra las sesiones de streaming y las descargas de archivos. En el reproductor HLS compatible de Tube Perverzija, permite guardar el video en formato TS con la calidad seleccionada, escribiendo los segmentos en disco. Esta función no admite todas las variantes HLS ni contenido cifrado o con pistas de audio separadas.

Consulta cómo activar el MP4 de ChocolateMoo y cómo funciona la precarga HLS de Tube Perverzija. [Compatibilidad en 0.3.1](docs/pruebas-0.3.1.md)

## Desarrollo y compilación

Requisitos para compilar en Windows x64

- Node.js 22.12+ o 24 LTS.
- Rust 1.95+ con el target `x86_64-pc-windows-msvc`.
- Visual Studio Build Tools con Desktop development with C++ y Windows SDK.
- Microsoft Edge WebView2 Runtime. FFmpeg solo es necesario para generar el video de la prueba de escritorio.

Desde `aplicacion-escritorio` en PowerShell

```powershell
.\scripts\prepare-sidecar.ps1
.\scripts\prepare-adguard.ps1
npm ci
npm run tauri dev
```

Para generar el instalador

```powershell
npm run tauri build -- --bundles nsis --target x86_64-pc-windows-msvc
```

El instalador queda en `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`. El instalador incluye el acceso directo del menú Inicio, las licencias, el binario original de Aria2 y AdGuard MV3 5.6.2 para Edge. Obtiene el runtime WebView2 si el equipo lo necesita. El código fuente de AdGuard está disponible en el archivo que acompaña al instalador y en el repositorio del proveedor. El ejecutable principal y `aria2c.exe` se instalan juntos.

## Pruebas

Desde `aplicacion-escritorio`

```powershell
npm run build
node --test .\scripts\hls-providers.test.mjs
cargo test --locked --manifest-path .\src-tauri\Cargo.toml
cargo build --locked --manifest-path .\src-tauri\Cargo.toml --features custom-protocol
node .\scripts\verify-desktop.mjs
```

La última prueba abre la aplicación real, genera un MP4 con FFmpeg y usa un perfil web de prueba temporal en Windows. Usa el puerto de depuración de WebView2 en localhost durante esa ejecución. Cierra cualquier instancia de Fast Aria2 Streamer antes de correrla. La prueba verifica el bloqueo de un anuncio simulado con AdGuard y reproduce un MP4 por segmentos bajo una política de medios de solo origen propio. También imprime los tiempos medidos en JSON.

## Documentación

- [Arquitectura y decisiones técnicas](docs/arquitectura-escritorio.md)
- [Plan de migración](docs/plan-escritorio.md)
- [Reporte de verificación y rendimiento](docs/rendimiento-escritorio.md)
- [Extensión y servidor originales](docs/extension-legacy.md)

El proyecto anterior de extensión y servidor se conserva por separado en [version-anterior](../version-anterior/).
