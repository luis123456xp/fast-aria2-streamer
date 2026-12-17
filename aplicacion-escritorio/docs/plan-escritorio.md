# Plan de migración

1. Mantener la extensión y el servidor Express como referencia. La línea base son 28 pruebas que cubren la selección de calidad, identificación de archivos, lectura de piezas verificadas y espera de rangos.
2. Crear una ventana Tauri 2 con dos superficies. La barra React tiene capacidad IPC local. Las pestañas WebView2 comparten un perfil persistente y operan con permisos independientes.
3. Detectar respuestas de video en WebView2. Verificar soporte de Range con las credenciales observadas para esa solicitud y mantener la reproducción original cuando la fuente sea incompatible.
4. Repartir el archivo en rangos verificados. Aria2 descarga cada pieza mediante un origen privado de Axum. Axum lee las piezas almacenadas y atiende los saltos del reproductor.
5. Verificar el flujo con un MP4 generado para las pruebas, cubrir las transiciones de inicio, salto y cancelación y empaquetar el ejecutable para Windows x64.
