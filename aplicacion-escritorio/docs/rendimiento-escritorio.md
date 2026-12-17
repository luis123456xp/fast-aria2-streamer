# Verificación y rendimiento de Fast Aria2 Streamer 0.1.0

## Entorno

Windows x64, compilación 26200, con WebView2 158.0.4370.61 y Aria2 1.37.0. La prueba de escritorio generó un video H.264 MP4 fast-start de 55 s y 9.33 MiB. El servidor de prueba exigió una cookie HttpOnly y entregó bloques de hasta 32 KiB cada 32 ms por conexión, con un límite nominal aproximado de 1 000 KiB/s.

## Rendimiento

Tiempos de la última ejecución con caché inicial vacía. El inicio se mide desde que se carga la página. Cada salto se mide hasta que el reproductor tiene datos para presentar cuadros en la posición solicitada.

| Medición | Sin aceleración | Con aceleración |
| --- | ---: | ---: |
| Primer evento de reproducción | 406 ms | 194 ms |
| Primera reproducción desde la caché de Axum | — | 1 868 ms |
| Salto a 42 s, sin búfer previo en esa posición | 66 ms | 1 647 ms |
| Regreso de 42 s a 4 s | 92 ms | 12 ms |

Con la aceleración activa, el reproductor empezó a usar el servidor local con 5.90 s reproducibles de los 55 s del video. En esa ejecución se observaron cinco solicitudes de segmentos concurrentes y el panel registró 1 776 KiB/s en una muestra. Los resultados corresponden al servidor de prueba. WebView2 empieza con la fuente original y cambia después de recibir la primera pieza. Pedir una zona fría requiere completar su pieza de 1 MiB, lo que explica la mayor latencia del primer salto. El regreso a una posición ya almacenada pudo servirse desde el disco.

## Verificaciones realizadas

| Verificación | Resultado |
| --- | --- |
| Extensión y servidor originales | 28 pruebas aprobadas antes de migrar |
| TypeScript estricto, Vite y compilaciones Rust | Aprobadas |
| Pruebas Rust | 2 unitarias y 2 de integración aprobadas |
| Navegación real | Pestañas, atrás, adelante, historial y favoritos comprobados |
| Sesión y preferencias | Cookie HttpOnly persistente, pestañas y favoritos restaurados tras reiniciar |
| Aislamiento | Una página externa no pudo invocar el comando de estado de la aplicación |
| Reproducción | Inicio parcial, saltos en ambas direcciones y fallback en un origen sin Range |
| Aria2 | Inicio bajo demanda, velocidad real, proceso sin ventana principal y terminación al cerrar |
| Instalador NSIS | Instalación de prueba, binario x64 de escritorio, acceso directo, arranque, cierre y desinstalación comprobados |
| Protocolo y caché | HTTP Range, tamaños, contenido exacto, reintento, rechazo sin credenciales, reutilización entre sesiones y eliminación LRU |

## Alcance de la verificación

Se usó un video generado localmente y se comprobó el fallback con el mismo video servido sin soporte para Range. No se midieron sitios de terceros, otro equipo Windows ni una máquina sin WebView2. El instalador generado carece de firma Authenticode. Los valores de este reporte son observaciones de una ejecución, con una ejecución preliminar que mostró la misma diferencia entre el salto a una zona fría y el regreso al búfer.

