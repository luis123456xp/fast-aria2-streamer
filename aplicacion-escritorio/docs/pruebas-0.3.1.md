# Compatibilidad de Fast Aria2 Streamer 0.3.1

## ChocolateMoo

En una página de reproducción compatible de ChocolateMoo, **Acelerar MP4** cambia del reproductor DASH a un MP4 que la propia página ofrece. La resolución del MP4 puede ser menor. Si falla la preparación, el reproductor recupera la fuente DASH. El flujo aplica el motor Aria2 al MP4 directo y mantiene su descarga al pausar.

El enlace público devolvió una página de verificación humana. Una prueba en WebView2 con un reproductor simulado verificó el control explícito, el salto autorizado de `/latest_version` a una URL sin extensión, la reproducción y la precarga de todo el video con el reproductor pausado. El control se mantuvo ausente en la página simulada de verificación.

## Tube Perverzija

El reproductor incrustado usa hls.js. Para video bajo demanda sin cifrado, WebView2 precarga en paralelo segmentos cercanos de la variante que selecciona el reproductor. Usa el cargador original y guarda los segmentos temporalmente en memoria. El límite de memoria sigue el tamaño de búfer de la configuración, con un máximo de 32 MiB. La precarga usa hasta seis conexiones y se desactiva si se aplica un límite de velocidad. El reproductor pide normalmente cualquier segmento que falte.

En el enlace público se verificó reproducción HLS a 854 × 480 y se observaron 49 segmentos servidos desde memoria en una corrida. La prueba local verificó dos variantes con contenido distinto, la recuperación tras un rechazo de precarga y la reproducción convencional para una lista cifrada. La verificación del cambio de variante utilizó el reproductor de prueba.
