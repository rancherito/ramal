# Ramal con gpui (experimento)

La misma app con otra interfaz: [gpui](https://gpui.rs), la librería del editor
Zed, y los componentes de [GPUI Kit](https://github.com/longbridge/gpui-kit).
Vive en la rama `experimento-gpui` para compararla con la versión egui; no la
reemplaza.

```bash
cargo run --release -- .     # desde esta carpeta; abre el repositorio indicado
```

Usa tu misma lista de repositorios y ajustes. Para no tocarlos, copia la
configuración a otra carpeta e indícala con `RAMAL_CONFIG_DIR`.

## Cómo está hecho

- `src/core.rs`: le da cuerda a `ramal::ui::App`, la lógica de siempre. Los
  comandos, los hilos, el remoto, los avisos y la IA son el mismo código.
- `src/main.rs`: la ventana, los atajos y lo que pasa de la lógica a los campos.
- `src/topbar.rs`, `sidebar.rs`, `history.rs`, `diff.rs`, `lists.rs`,
  `dialogs.rs`, `menu.rs`: lo que se ve, una parte por archivo.
- `src/style.rs`: colores (los de `src/ui/theme.rs`), íconos y controles.
- `iconos/`: los trazos de `src/ui/icons.rs`, en SVG.
- `sin-web/`: reemplazo vacío de la parte de gpui para navegadores, que choca con
  egui por la versión de una dependencia.

En la versión egui solo cambió la visibilidad de algunas funciones y campos.

## Qué falta

- Vista previa de imágenes, audio, video, SVG y Markdown.
- Quedarse en segundo plano al cerrar, el menú de macOS y la animación al abrir.
- Elegir el editor en los ajustes.
- Separar la lógica de egui: hoy lo sigue usando como reloj, así que el programa
  lleva las dos librerías dentro.

## Probarla sin mirar

Con `--features driver` atiende órdenes por la entrada estándar y guarda
capturas, sin tomar el control de la pantalla:

```bash
cargo build --features driver
printf 'wait 2000\nkey cmd-2\nwait 500\nscreenshot /tmp/historial.png\nquit\n' \
  | GPUI_KIT_DRIVER=stdin RAMAL_CONFIG_DIR=/tmp/copia target/debug/ramal-gpui .
```
