# Ramal

Cliente Git de escritorio nativo, en Rust. Sin Electron ni navegador embebido.

## Usar

```bash
scripts/bundle.sh          # compila y arma dist/Ramal.app
cargo run --release -- .   # abre la carpeta actual sin empaquetar
```

| Atajo | Acción |
| --- | --- |
| ⌘K | Buscar rama, repositorio o acción |
| ⌘T / ⇧⌘B | Desplegar los repositorios / las ramas y borradores |
| ⌘1 / ⌘2 | Cambios / Historial |
| ⌘↩ | Commit |
| ⇧⌘L / ⇧⌘P | Traer / Enviar |
| ⇧⌘N | Nueva rama |
| ⇧⌘E | Abrir en el editor |
| ⌘B | Mostrar u ocultar el panel lateral |

Arriba, el repositorio y la rama: un clic en cada uno despliega su lista. El panel
lateral muestra los archivos cambiados y la caja del commit, el historial o lo que
está por traer; a la derecha va el diff. En el historial, los archivos del commit
elegido van debajo de la lista, y la línea que los separa se arrastra. La cuenta y
los ajustes están en el círculo de la esquina.

En el diff, clic en la barra ámbar incluye o quita un bloque del commit; clic o
arrastre sobre los números, líneas sueltas. Clic derecho para descartar.

## Varios repositorios

Un clic en el repositorio abierto despliega la lista de todos, con su estado: `•3`
archivos cambiados, `↓2` commits por traer, `↑1` por enviar. Se filtra al escribir,
y ⌘T e Intro vuelven al último que usaste. «Agregar» importa la lista de GitHub
Desktop (con alias), busca repositorios en una carpeta, abre, clona o crea. Con la
lista cerrada, el número junto al nombre dice cuántos otros tienen algo pendiente.
El estado se relee al volver a la ventana.

Si la carpeta de uno ya no existe, un clic en él permite volver a descargarlo en el
mismo lugar, indicar a dónde se movió o quitarlo de la lista.

Al abrir un repositorio se consulta su remoto en segundo plano, si la última
consulta tiene más de un minuto; luego cada 10 minutos. Pasar de largo por la
lista no consulta nada, y tras un fallo se espera cada vez más. Para los demás,
«Buscar en todos». La decisión está en `src/sync.rs`.

## Línea de comandos

El mismo binario sirve para agentes y scripts: responde JSON, no pregunta nada y
usa los alias de la lista. `ramal help` muestra todos los comandos.

```bash
ramal repos --pending
ramal status -r "web - docs"
ramal commit -r "web - docs" -m "docs: corrige enlace" DEMOS.md
ramal push -r "web - docs"
ramal pull --all        # adelanta los atrasados que estén limpios
ramal app status
```

Cubre todo lo que hace la app. Lo difícil de revertir (forzar un envío, borrar
ramas o borradores, abortar, publicar en abierto) sale con código 3 y explica su
efecto hasta que se repite con `--yes`.

## En segundo plano

Cerrar la ventana, ⌘W o ⌘Q la ocultan: Ramal sigue consultando los remotos del
repositorio abierto, los recientes y los fijados, y muestra en el Dock cuántos
tienen commits por traer. Para salir por completo, ⌥⌘Q o «Salir» en el Dock. Se
desactiva en Ajustes. En Windows y Linux la ventana se minimiza.

## Vista previa

Las imágenes (PNG, JPEG, GIF, WebP, BMP, ICO, TIFF) se comparan lado a lado o
deslizando. De un video se ve un fotograma, con duración y medidas, y se abre en
tu reproductor; el audio suena dentro de la app. Ambos usan AVFoundation: en
Windows y Linux se abren en la aplicación predeterminada. Un `.svg` se dibuja con «Vista» (solo en macOS). En un `.md`, el botón «Vista» muestra el documento con lo agregado
en verde y lo quitado en rojo. Nunca se descargan imágenes de internet.

## Credenciales

Antes de cada commit se revisa lo que se agrega: contraseñas, tokens conocidos,
claves privadas, direcciones con clave y archivos como `.env`. Si hay algo, Ramal
dice el archivo y la línea, nunca el valor, y deja quitarlo o seguir. Desde la
línea de comandos el commit falla, salvo con `--allow-secrets`. Es una ayuda, no
una garantía: no reconoce todas las formas de guardar una clave.

## Ver antes de integrar

Cuando el remoto tiene commits nuevos aparece la pestaña «Por traer» (⌘3): cada
commit, o todos juntos, con su diff. Avisa qué archivos chocarán con tus commits
y cuáles tienes modificados. Nada cambia en la rama hasta pulsar «Traer».

## Cuenta

Usa la sesión de GitHub CLI (`gh`), o la inicia desde la app con un código en
github.com. Ramal no ve la contraseña ni guarda el token.

## Cómo está hecho

- `src/git/`: motor. Llama al `git` del sistema, así respeta hooks, credenciales, firma y LFS. No depende de la interfaz.
- `src/engine.rs`: hilos de trabajo. La interfaz nunca espera a git, y las lecturas conservan solo el último pedido.
- `src/repos.rs`: lista de repositorios, su estado en paralelo e importación (`src/leveldb.rs` lee la base de GitHub Desktop, solo lectura).
- `src/github.rs`: cuenta, a través de `gh`.
- `src/watcher.rs`: detecta cambios en disco; en reposo no se ejecuta nada.
- `src/desktop.rs`: ocultarse, menú, Dock y barra de título.
- `src/bulk.rs`: buscar cambios en muchos repositorios. Pregunta a GitHub por lotes dónde está cada rama y solo trae lo que cambió; lo demás usa `git fetch`.
- `src/ai.rs`: mensaje de commit escrito por Claude Code o Codex. Usa la cuenta que ya tengan, sin herramientas ni los ajustes de la terminal, y no envía nada si hay credenciales.
- `src/ui/logo.rs`: la marca, con las mismas formas que `scripts/icon.py`.
- `src/ui/splash.rs`: animación al abrir, con el mesh de Suite portado a OpenGL.
- `src/ui/remote.rs`: cuándo y cómo se consulta el remoto desde la app.
- `src/ui/palette.rs`: buscador ⌘K y los paneles que se despliegan con los repositorios (`repolist.rs`) y las ramas (`branches.rs`).
- `src/ui/`: interfaz con egui. Listas y diffs dibujan solo lo visible.
- `src/highlight.rs`: colores de sintaxis, sin gramáticas en memoria.

Reglas que conviene no romper:

- Al hacer commit se rearma el índice con lo elegido en pantalla. Lo que el usuario no vio nunca entra (`patch::remap`).
- Todo descarte deja antes una copia en la Papelera.
- Una lectura puede ser reemplazada por otra más nueva antes de empezar. Lo que iba a leer lo hereda la siguiente (`engine::Owed`), o Ramal creería que no hay remoto.
- Antes de crear algo en GitHub se comprueba que el repositorio no tenga ya un remoto.
- `GIT_LITERAL_PATHSPECS` solo va en comandos que reciben rutas: `git stash -u` falla en silencio con él.
- `status` usa `--ignore-submodules=dirty`; sin eso, un repositorio con muchos submódulos tarda casi 1 s en vez de 12 ms.

## Pruebas

```bash
cargo test                                            # motor, contra repositorios temporales
cargo run --release --example bench -- <repo> <archivo modificado>
cargo run --release --example bench -- lista <carpeta>
cargo run --example capture -- <repo> <carpeta> <guion>   # maneja la app real y guarda capturas
```

Probado a mano solo en macOS (Apple Silicon). GitHub Actions compila en cada
cambio para macOS, Windows y Linux; los binarios quedan en la pestaña Actions
durante 30 días. No están firmados por Apple ni Microsoft.

## Licencia

Todos los derechos reservados. El código es público solo para leerlo: no se
permite usarlo, copiarlo ni modificarlo. Ver [LICENSE](LICENSE).
