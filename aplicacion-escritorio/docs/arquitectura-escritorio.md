# Arquitectura de escritorio

## Navegador

La ventana Tauri aloja una vista local React y una vista WebView2 por pestaña. Las vistas de los sitios comparten un perfil WebView2 persistente. La interfaz local usa su propio directorio de datos. Las páginas externas tienen la mensajería de WebView2 y los objetos del host deshabilitados. La capacidad IPC de Tauri autoriza únicamente a la vista local `chrome`. Rust comprueba también la etiqueta y el origen de cada invocación.

WebView2 gestiona la pila de navegación, las cookies y las descargas convencionales. Rust persiste pestañas abiertas, favoritos e historial. Las URL que se escriben en esta parte del perfil conservan ruta y origen y omiten consulta y fragmento. Los registros de aplicación contienen mensajes fijos y niveles. El panel de registro se reinicia con cada ejecución.

## Bloqueo de publicidad

Las vistas de sitios habilitan las extensiones de WebView2. La aplicación carga en su perfil la edición oficial de AdGuard MV3 para Edge. La interfaz privilegiada conserva su propio perfil, sin extensiones. El ajuste de AdGuard activa o desactiva la extensión en el perfil compartido y afecta a las solicitudes siguientes. El indicador de escudo refleja el estado que comunica WebView2. La preparación descarga la versión fijada, comprueba el SHA-256 publicado por el proveedor e incluye sus avisos de licencia. [AdGuard Browser Extension 5.6.2](https://github.com/AdguardTeam/AdguardBrowserExtension/releases/tag/v5.6.2)

## Flujo de streaming

1. Rust observa en WebView2 respuestas GET exitosas para video directo. Usa la URL final de la solicitud observada, el tipo de medio y un conjunto acotado de encabezados del navegador. Si el sitio redirige al CDN, registra esa cadena dentro de cada pestaña. Reconoce extensiones de video con barra final, como `.mp4/`.
2. El motor revalida que la fuente acepte `bytes=0-0` y que devuelva un total verificable. Usa `If-Range` con un ETag fuerte o una fecha de modificación cuando están disponibles. Las solicitudes de Rust no siguen redirecciones.
3. El motor divide el recurso en piezas de 1 MiB. Axum presenta cada pieza como un recurso interno de alcance limitado. Aria2 la descarga por JSON-RPC y escribe un archivo temporal. Axum verifica el rango y la longitud exacta antes de permitir que se almacene la pieza.
4. Rust comparte el lector de piezas con el servidor HTTP de loopback y con WebView2. La ruta nativa entrega rangos con una respuesta del mismo origen y la misma ruta de video que el reproductor espera. La autorización de la ruta nativa exige la pestaña, URL y token exactos. Un flujo COM entrega cada respuesta de WebView2 con un máximo de dos piezas. El encabezado `Content-Range` declara el tamaño total para que el reproductor pueda solicitar los rangos siguientes y saltar a otra posición.
5. Una vez disponible la primera pieza, un adaptador de DOM actualiza la fuente del mismo elemento HTML `video`. Conserva la posición y el estado de pausa. Ante un error, vuelve a cargar la fuente original. El sitio sigue siendo responsable de los controles, reproducción y codecs.
6. Si el recurso cabe en la caché configurada, un único trabajo por recurso descarga las piezas restantes aun cuando se pausa el video. En cuanto el origen acepta el primer rango, el trabajo empieza a ocupar las demás conexiones y repone cada transferencia que termina. Las solicitudes del reproductor comparten cerrojos y conexiones con ese trabajo. Las solicitudes que ya esperan un permiso se atienden antes de iniciar otra pieza de fondo.
7. Si el recurso supera el límite de caché, el motor sigue precargando una ventana contigua alrededor de la posición solicitada. Los datos salen del disco pieza por pieza con contrapresión. El indicador de búfer mide bytes contiguos a partir del cursor de entrega. El progreso total cuenta todas las piezas del video que siguen en la caché, incluidas las que están separadas por saltos.

## Ciclo de vida, caché y concurrencia

- Se inicia un solo daemon Aria2, bajo demanda, con RPC en IPv4 loopback y secreto aleatorio. El proceso se lanza sin consola y queda vinculado a un Windows Job Object. Se reintentan los puertos ocupados. Al cerrar se cancela el servidor, se solicita la salida por RPC y se termina el proceso si excede el plazo.
- Las piezas activas tienen cerrojos por recurso e índice. Las pestañas con la misma representación y mismos encabezados comparten piezas. El límite por recurso es configurable y el límite global es de 24 transferencias. El límite de velocidad se aplica conjuntamente a las conexiones de cada recurso.
- Las claves de caché son hashes de la URL completa, el contexto de solicitud y la versión del objeto. Las piezas sin validador solo se reutilizan durante la ejecución actual. La caché elimina por uso menos reciente y limpia temporales durante el arranque. Borrar caché desde la interfaz puede hacer que una pieza activa se vuelva a descargar.
- El servicio Axum solo escucha en `127.0.0.1`, con un puerto que asigna el sistema. El token de reproducción se revoca al cerrar o navegar la pestaña y expira tras cuatro horas. Las URL de origen, encabezados y tokens quedan fuera del registro. No se reproduce un recurso desde caché si la verificación del origen falla.

## Decisiones y límites

- El motor utiliza Aria2 para la escritura y el seguimiento de cada pieza. Mantener este sidecar permite distribuir una primera versión con el motor previo. La interfaz de descarga ya recibe un descriptor de pieza, por lo que puede sustituirse en el futuro por un escritor Tokio y comparar rendimiento y recuperación antes de retirar Aria2.
- El detector de escritorio trabaja con la fuente elegida por el reproductor. La selección automática de resolución y los aliases específicos de la extensión siguen disponibles en el flujo original. La aplicación no intenta adivinar que dos URLs firmadas diferentes representan el mismo archivo.
- El motor Aria2 recibe MP4, WebM u Ogg del documento principal con una respuesta HTTP Range verificable. Un MP4 con el índice al final depende de que el reproductor solicite ese intervalo.
- ChocolateMoo permite elegir MP4 cuando el reproductor publica esa fuente junto a DASH. El iframe de Tube Perverzija precarga en memoria segmentos HLS no cifrados con el cargador del propio reproductor. Las demás fuentes siguen el flujo de su reproductor. [Compatibilidad en 0.3.1](pruebas-0.3.1.md)
- Las ventanas emergentes permitidas se convierten en pestañas internas. Los sitios que necesitan un diálogo enlazado con el abridor para OAuth o pagos pueden requerir un flujo alternativo en el propio sitio.
- El rendimiento depende del límite y de las políticas del servidor. En una conexión que ya llena el ancho de banda, la precarga puede consumir datos adicionales y el cambio de fuente añade latencia.

## Referencias técnicas

- [Capacidades y aislamiento de vistas en Tauri 2](https://v2.tauri.app/security/capabilities/)
- [Distribución de sidecars en Tauri 2](https://v2.tauri.app/develop/sidecar/)
- [Eventos de recursos de WebView2](https://learn.microsoft.com/microsoft-edge/webview2/how-to/webresourcerequested)
- [Código oficial de Aria2 1.37.0](https://github.com/aria2/aria2/releases/tag/release-1.37.0)
