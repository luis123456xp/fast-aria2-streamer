# Pruebas de Fast Aria2 Streamer 0.3.0

## Descarga continua

La prueba de integración sirvió 70 MiB más 529 bytes en Windows x64. El servidor de prueba entregó 64 KiB cada 90 ms por conexión. El motor usó piezas de 1 MiB, hasta 16 conexiones, búfer de 20 MiB, caché de 1 GiB y velocidad sin tope en la aplicación.

| Escenario | Resultado |
| --- | --- |
| Descarga continua | 16 conexiones simultáneas en 56 muestras separadas por 100 ms. Archivo completo en 8,78 s, con un promedio de 7,97 MiB/s de inicio a fin y un pico de 10,51 MiB/s en muestras de 1 s. |
| Primer salto | Llegó a la pieza 68 en la segunda ronda y devolvió los bytes esperados, a los 3,76 s desde el inicio. |
| Reproductor pausado | El servidor entregó las 71 piezas exactamente una vez. La caché llegó al 100 % sin más solicitudes del reproductor. |
| Reapertura | El origen recibió la prueba de disponibilidad de 1 byte. El motor recuperó todas las piezas desde disco. |
| Caché de 64 MiB | El video no cabía. El motor completó la pieza inicial y 20 MiB más en 5,42 s, alcanzó 15 conexiones de precarga y quedó ocioso al terminar la ventana. |

La última fila reproduce el comportamiento de la precarga por ventana con el mismo origen simulado. Las velocidades de la prueba no predicen el rendimiento ni los límites de concurrencia del CDN.

Pasaron las dos pruebas unitarias y las tres pruebas de integración. La compilación de la interfaz también completó la verificación de TypeScript.

## Reproducción en el enlace indicado

El sitio reprodujo su variante de 640 × 360 en WebView2. Se verificaron 2,40 s de reproducción con la ruta acelerada y respuestas HTTP 206. Durante 1,7 s de pausa, la caché avanzó de 3 a 4 MiB. La comprobación usó un perfil temporal, cuatro conexiones y un límite de 1024 KiB/s. El control de calidad de la página no cambió a 4K en esta corrida.
