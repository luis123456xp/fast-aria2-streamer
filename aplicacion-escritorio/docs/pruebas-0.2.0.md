# Pruebas de Fast Aria2 Streamer 0.2.0

Las pruebas se ejecutaron en Windows x64 con WebView2. Los tiempos corresponden a esas corridas y dependen de la red y del origen.

## Escritorio con servidor local

El MP4 de 55 s se sirvió con un límite de 1000 KiB/s por conexión. AdGuard MV3 5.6.2.9 bloqueó una solicitud de anuncios. Al desactivarlo, la misma solicitud llegó al servidor. Se comprobó la persistencia de cookies tras reiniciar, así como la reproducción convencional cuando el servidor no admite rangos. El MP4 redirigido se reprodujo con la política `media-src 'self'`.

| Métrica | Observación |
| --- | --- |
| Inicio convencional | 328 ms |
| Primer inicio con aceleración habilitada | 173 ms |
| Transición al flujo de WebView2 | 3147 ms con 11,795 s de video disponibles |
| Transferencia durante el flujo acelerado | 4 conexiones simultáneas, 2450 KiB/s observados, 8 segmentos completos |
| Saltos en el flujo acelerado | 2751 ms hacia delante y 7 ms de regreso |

El proceso auxiliar de aria2 mantuvo la ventana oculta y terminó al cerrar la aplicación.

## Reproducción en el enlace indicado

El MP4 real de 38,77 MB y 368 s se reprodujo a 640 × 360 con AdGuard activo. Con la compilación final, la comprobación automatizada observó 2,12 s de reproducción nativa y la pestaña en modo acelerado 4147 ms después de solicitar reproducción. WebView2 pidió rangos consecutivos de 2 MiB. La reproducción convencional llegó al estado `HAVE_ENOUGH_DATA` en una prueba separada.
