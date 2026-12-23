# Cambios

## 1.1.0

**Nuevo**
- La app se actualiza sola desde GitHub (automático al abrir o con un botón).

**Errores corregidos**
- Si una respuesta USB llegaba tarde, los comandos siguientes quedaban desfasados y
  la imagen no volvía hasta reconectar.
- Si el sensor dejaba de enviar imagen (USB saturado, suspensión), la app se quedaba
  esperando para siempre. Ahora reinicia el flujo a los 3 segundos.
- En PCs lentas el tiempo de proceso se sumaba al intervalo y bajaba los fps.
- Cambiar resolución o formato con otra app usando la cámara cortaba la imagen. Ahora
  sigue con el formato anterior y aplica el cambio al cerrarse esa app.
- Elegir un dispositivo de la lista justo cuando desaparecía podía cerrar la app.
- Un fallo en un hilo podía abortar todo el programa desde el aviso de libusb.
- El primer toque a subir/bajar el motor saltaba al ángulo guardado de otra sesión.
- Cada 3 segundos se abría de nuevo cada cámara virtual, aunque la usara otra app.

**Seguridad**
- «Configurar sistema» ya no escribe un script temporal que luego ejecuta root.
- Los permisos USB dejan usar el Kinect solo a quien tiene la sesión abierta, no a
  todos los usuarios del equipo.

**Rendimiento**
- Debayer, espejo y perfiles de color unas 4 veces más rápidos, con los mismos píxeles.
- Los fotogramas repetidos ya no se convierten otra vez.
- La interfaz duerme hasta que hay algo que dibujar, dibuja como mucho 60 veces por
  segundo y no prepara la vista previa si está minimizada.
