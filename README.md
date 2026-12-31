# Oxide

<p align="center">
  <img src="assets/oxide-logo.png" alt="Oxide" width="220">
</p>

<p align="center">
  <strong>Headless Mindustry server in Rust</strong><br/>
  <em>independently authored · authoritative · built for high load</em>
</p>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-0.5.0-orange">
  <img alt="channel" src="https://img.shields.io/badge/channel-alpha-yellow">
  <img alt="target" src="https://img.shields.io/badge/Mindustry-v8%20160.9%20%2B%20160.5-2ea44f">
  <img alt="license" src="https://img.shields.io/badge/license-Apache--2.0-blue">
  <a href="https://discord.gg/AQ6Awkk48w"><img alt="Discord" src="https://img.shields.io/badge/Discord-join%20the%20community-5865F2?logo=discord&logoColor=white"></a>
  <img alt="lang" src="https://img.shields.io/badge/Rust-2021-dea584">
</p>

<p align="center">
  <a href="#english">English</a> · <a href="#español">Español</a>
  · <strong><a href="https://discord.gg/AQ6Awkk48w">Community Discord</a></strong>
</p>

| | |
|---|---|
| **Product** | `0.5.0` |
| **Crate** (`Cargo.toml`) | `0.5.0` |
| **Compatibility target** | Mindustry v8 **160.9** and **160.5** ([release pins](compat/current.toml)) |
| **Historical smoke baseline** | desktop.jar **158.1** (many harnesses still named `*_158`) |
| **Original code license** | Apache-2.0 — [LICENSE](LICENSE), [NOTICE](NOTICE), [THIRD_PARTY.md](THIRD_PARTY.md) |
| **Official campaign maps** | GPLv3 (Anuken) — [third_party/mindustry-maps](third_party/mindustry-maps/) |

## Project guides

- [Run the server](#run) · [Verify both clients](#verify) · [Ejecutar el servidor](#ejecutar-el-servidor)
- [ARCHITECTURE.md](ARCHITECTURE.md) — modules, protocol, building recipe *(English)*
- [CONTRIBUTING.md](CONTRIBUTING.md) — pull requests *(English + Español)*
- [AGENTS.md](AGENTS.md) — coding-agent constraints and task-specific reading *(English)*
- [navigation.md](navigation.md) — locate code, query the target JAR, run client harnesses *(English)*
- [gaps.md](gaps.md) — open divergences with code anchors and closure evidence *(English)*
- [SECURITY.md](SECURITY.md) — vulnerability reports *(English)*
- [benchmark.md](benchmark.md) — matched load tests with the pinned headless releases *(English)*
- [THIRD_PARTY.md](THIRD_PARTY.md) — provenance *(English)*

---

# English

**Oxide** is an independent Rust server for vanilla Mindustry multiplayer. Run one process and connect unmodified clients from **160.9 and 160.5 to the same match**. Rust owns the simulation, validates player actions and streams authoritative state. The official releases are maintained by [Anuken](https://github.com/Anuken/Mindustry).

## Run

Install a current stable Rust toolchain, a C compiler and the zlib development files. From the repository root, start a local survival match.

```bash
cargo run --release --locked -- --no-tui --port 6567 --save-file world-delta.json
```

Wait for `Headless Console Ready`. In either client, open **Play → Join Game → Add Server** and enter `127.0.0.1:6567`. For other machines, use the host's address and allow **TCP and UDP** on the same port. Type `status` and `players` in the server console to confirm the join.

The default game address is `0.0.0.0`. For local use, choose `--bind 127.0.0.1` or `--bind ::1`. Both disable LAN multicast. `config port 7123` sets the port for the next startup or for a new game after `stop`. An explicit `--port` takes precedence for one process. With `--port 0`, direct connections use the port printed at startup. For automatic discovery, choose a port from 1 to 32767 because the official client reads a signed number.

The launcher selects the dashboard for an interactive terminal. Use `--tui` to force it, `--no-tui` for the line console and `--help` to inspect the available options. Unattended runs continue after standard input closes. Use `--start-paused` to let players join a saved match before the first simulation step, then enter `pause off` to resume.

Use `exit` or Ctrl+C to shut down. On Unix, a service manager can send `SIGTERM`. Oxide saves the world and administration data before exiting, even when paused. Wait for `Shutdown complete` before moving the files. A failed final write returns a nonzero exit code.

### Choosing a simulation

| Server option | World behaviour | Joining clients |
|---|---|---|
| `--simulation-version 160.9` (default) | Current patch | 160.9 and 160.5 |
| `--simulation-version 160.5` | Previous patch | 160.9 and 160.5 |

Both clients send **build 160**. That number contains no patch identifier, so each world has one simulation profile. Keep the advertised build at `160`. The `--build` option controls the listing. To keep the earlier simulation, start the same binary with the previous profile.

```bash
cargo run --release --locked -- --simulation-version 160.5 --save-file world-legacy.json
```

A gameplay difference appears when one of a team's several cores moves to a team without a core. The 160.5 profile preserves the shared item storage until reload. The 160.9 profile apportions the stock between teams.

The profile also controls build plans and teammate previews. For rotating blocks, 160.5 keeps the incoming direction byte and 160.9 reduces it to one of four directions. This also applies to builder and build tower queues loaded from MSAV.

### Worlds and recovery

In editor mode you can paint floors and overlays under existing buildings. A floor plan keeps the ore on that tile. A world processor changing the floor with `setblock floor` clears the ore. JSON restores the current order of wave markers. Loading an MSAV scans them in map order.

Start a custom map from a local Mindustry file. Keep a separate checkpoint for each base map.

```bash
cargo run --release --locked -- --map-file third_party/mindustry-maps/frontier.msav \
  --mode survival --save-file world-frontier.json
```

The server runs without a JVM. For autonomous base construction, place the selected release's desktop JAR under `.cache/mindustry/` or pass its path with `--base-parts-jar`. Oxide reads the designs as data. The JAR stays outside the binary.

| Console command | Effect |
|---|---|
| `help`, `version`, `status`, `players` | Inspect commands and the current match |
| `maps all`, `maps custom`, `maps default` | List readable maps from the installation, `maps/` or both |
| `host <map> <mode>`, `nextmap <map>` | Start a fresh match immediately or choose the next round |
| `mode sandbox`, `mode survival` | Change the active mode. Attack, PvP and editor presets are available too |
| `rules add coreCapture true` | Give a destroyed core to its last attacking team. An unclaimed core becomes derelict. |
| `rules add teams {1:{buildSpeedMultiplier:1.5}}` | Replace all team overrides. Use `rules teams {1:{buildSpeedMultiplier:1.5}}` to patch just this field. Older admin files still apply patches. |
| `pause on`, `pause off`, `runwave` | Pause, resume or start a wave |
| `save before`, `load before` | Write or restore an Oxide JSON slot |
| `save-msav before`, `load-msav before` | Export or resume a native Mindustry match |
| `saves` | List available slots |
| `config startCommands config motd Welcome,config autoPause true` | Run commands in order at startup. Leave no space after the comma. Clear with `config startCommands default` |
| `name-ban add ^bot(?![a-z])` | Reject names starting with `bot` unless the next character is an ASCII letter. Remove the filter with `name-ban remove ^bot(?![a-z])`. |
| `name-ban add ^([a-z]+)-\1$` | Reject a repeated word such as `Blue-blue`. See [name filter limits](gaps.md#console-name-filters). |
| `config autoPause true` | Pause when the last confirmed player leaves |
| `config autosave true`, `config autosaveAmount 10`, `config autosaveSpacing 300` | Rotate native saves every 300 seconds of play |
| `config motd Welcome`, `config showConnectMessages false` | Set a private greeting or hide public connection notices |

A new dedicated server starts with `shuffle custom`. It selects installed custom maps when available and falls back to the built-in maps otherwise. Use `shuffle all` to mix both pools. Existing administration files retain their rotation. With a matching local JAR (`--campaign-jar` or the cache), the default pool contains the 18 registered multiplayer maps. Use `host Molten_Lake survival` or a file path. Bare `host` picks a survival map from the configured pool and keeps a pending `nextmap`. Discovery advertises the editor title. The historical embedded world keeps the save key `maze` and advertises `Wasteland`.

With `shuffle none`, a queued `nextmap` runs once. At the next game over without a destination, the dedicated server disconnects players and releases its sockets. Use `host` with a map name to reopen it. Older sequential rotations keep cycling until an operator explicitly changes the shuffle setting. Managed campaigns wait for a sector command after defeat.

Use `reloadmaps` to rebuild the rotation. Bare `nextmap` advances it immediately. Slot names can contain up to 64 ASCII letters, digits, hyphens or underscores. `saves` lists both formats alongside the configured checkpoint.

With `--save-file world-delta.json`, the example slots are `world-delta-before.json` and `world-delta-before.msav`. JSON readers accept existing Oxide revisions 1–15 and write revision 15. Native exports use Mindustry Save13. **Back up the original map, checkpoint and `admin-data.json` before upgrading.** Use `--map-file` to start from a map and `load-msav` to resume a running match with its saved rules and clocks.

A new JSON slot can restore a different map, including its dimensions and preset. `load` disconnects players after the replacement is saved. For older slots without an identified base, select the original map first.

After a rotation, restart with the same `--save-file` and map catalog. Revision 15 records the preset, byte count and CRC32 of the base MSAV. Starting with `--map-file`, resuming a native save or switching to an external file stores the map base next to the checkpoint in `match-bases/`. Omit `--map-file` on subsequent starts so Oxide can select the saved map. If you pass a file again, its contents must match the checkpoint. **Keep this directory with the JSON slots**, including older slots. Oxide leaves these copies in place. Older binaries ignore the new field and may require manual map selection.

`stop` closes player connections and releases TCP and UDP. The next `host`, `nextmap` or restore binds the configured port. An explicit `--port` keeps the same endpoint, including the one chosen for `--port 0`. If either protocol is busy, the world and the queued map stay unchanged.

If `unitPayloadUpdate` is enabled, a factory carried by an Oct can still hold a reference to a unit it has already released. Use JSON to keep that reference across restarts. Both official builds and Oxide read the passenger and the active unit separately from MSAV. Raising the cap after a native reload can release a second unit.

A JSON checkpoint supports up to 50,000 top-level units and 50,000 player profiles. Profiles include past visitors. Older Oxide builds cannot reopen saves with more than 4,096 units or 1,024 profiles. MSAV and the initial network transfer count units, fires, puddles, weather and launch payloads together against the same 50,000-entity limit. A failed save leaves the previous file in place.

Native rotation is off by default. When enabled, the first active frame after loading can save immediately. Choose an exact file from `saves` with `load-msav auto/<filename>.msav`. Both official builds select the **oldest** modification time for `loadautosave`, with ties possible after rounding. Oxide preserves that choice and uses the older JSON slot `autosave1` for managed campaigns or when no native autosave exists. See the [recovery checks](navigation.md#administration-and-sessions).

`config <key> default` restores the official value. For example, `config snapshotInterval default` selects 200 ms. A fresh Oxide installation uses 50 ms.

Local logs in `logs/log-N.txt` rotate at the first write after the active file exceeds `config maxLogLength` bytes (5 MiB by default). Use `config logging off` to stop file output and `config debug true` for more detail. Explicit `RUST_LOG` filters take priority.

`config socketInput true` enables a single local TCP console on `localhost:6859`. Set `socketInputAddress` and `socketInputPort` before enabling it. **Any local process that connects gets full operator access without a password.** Only loopback addresses are allowed. Leave it off on shared hosts.

Use `playerlimit 12` to set a positive admission cap and `playerlimit off` to
remove it. Older Oxide consoles also disabled the cap on `playerlimit 0`.
The vanilla command leaves it unchanged on zero or overflow. Existing
saved limits still load, including zero for unlimited admission.

Use `config whitelist true` to restrict admission to listed clients.
`config allowCustomClients true` also accepts other version labels and the
custom build number `-1`. It defaults to off. Clients still need to speak
the supported protocol and use vanilla content.

Legacy admin and whitelist grants may only contain a UUID. The first admitted connection binds an unbound grant to its server-specific client identifier. Oxide persists a fingerprint. Review existing grants before opening the port to other players. See [SECURITY.md](SECURITY.md).

By default an unregistered packet ID closes TCP. An invalid UDP datagram
leaves the connection open. `config strict false` retains the older warning
and skip policy for well-formed unknown IDs. It also relaxes duplicate
connection checks, movement verification and content validation. Position
checks follow the saved connection policy after restart. The first movement
packet has a 16 ms allowance. Both supported clients use
registered IDs.

### Managed campaigns

Use a dedicated save file. To make all stock maps and derelict designs available,
download the matching desktop JAR locally. The Rust server reads it as a ZIP file.
For 160.5 add `--previous` to the download and `--simulation-version 160.5`
to the server command, then change the JAR filename to `160.5.jar`.

```sh
python3 tools/fetch_current_mindustry.py --output-dir .cache/mindustry
cargo run --release --locked -- --no-tui --save-file campaign.json --campaign-jar .cache/mindustry/160.9.jar
```

In the host console, enter `campaign play groundZero` for Serpulo or
`campaign play onset` for Erekir. Check progress with `campaign status`.
The host owns the campaign. Clients see objective, research and map updates.
The status report lists captures, losses, waves, construction, production
and casualties by planet. These totals start when the server first records
the events. Existing sectors keep their individual capture and loss counts.

| Console command | Effect |
|---|---|
| `campaign play <sector>` | Visit a base or open an available sector directly. Unlock and shield checks still apply. |
| `campaign research conveyor` | Spend available materials on an eligible project. Partial payments persist. |
| `campaign launch frozenForest copper=126 lead=45` | Pay for the core and cargo from an eligible base once the destination is unlocked. |
| `campaign export groundZero` | Set a same-planet freight destination. Choose `campaign pads modern` or `campaign pads legacy` for the pad rules. |
| `campaign rules difficulty hard` | Change the active planet's campaign settings. |

Use names or addresses such as `serpulo-12`. Serpulo has 194 generated
sectors in addition to the 95 preset maps across both planets. A paid
launch to a generated sector needs an adjacent captured base with a
Foundation or Nucleus. Erekir uses its preset launch routes. The normal
`host` command starts a standalone match.

**Back up the checkpoint, named slots, the adjacent `campaign-sectors/`
directory and `admin-data.json` together.** Restart with the same arguments
and no explicit map to resume the active sector. A single MSAV contains
one world. Other sector balances, research and routes live in the JSON
checkpoint. Older slots can still reference earlier MSAV generations.
On restart the server rebuilds the 60-second production history from
the saved rates. Restoring a named slot keeps its individual samples.
If linked storage receives more than the core can hold, the checkpoint
keeps the excess. A delivery or payment can reduce that item's balance
to capacity. Returning to the sector applies the limit to all items.

## Verify

For a reproducible demonstration, use Python 3.11+ and JDK 17. Download the exact desktop releases into the local cache and run the two-client test twice.

```bash
set -e
export OXIDE_SMOKE_PROFILE=debug
python3 tools/fetch_current_mindustry.py --output-dir .cache/mindustry
python3 tools/fetch_current_mindustry.py --previous --output-dir .cache/mindustry
python3 tools/smoke/smoke_mixed_clients.py 6602 --mode survival
python3 tools/smoke/smoke_mixed_clients.py 6603 --mode sandbox --simulation-version 160.5
python3 tools/smoke/smoke_resume.py 6616
```

The first two runs open one server and two real TCP/UDP clients. The 160.9 client builds and the 160.5 client dismantles. Each client must report `SMOKE_OK mixed`, including the placement, idle interval, removal and chat. The recovery test also submits a truncated save and checks that the clients can still receive complete worlds without reconnecting. Inspect the logs under the printed `target/` trial directory.

See [the client harness](navigation.md#client-in-the-loop-harness) for additional scenarios and [the validation matrix](CONTRIBUTING.md#validation) for Rust, architecture, concurrency and the four-JAR comparison.

## Alpha status

Oxide runs an authoritative multiplayer world with mining, production, transport, power, building, player and unit control, logic processors, waves, combat, chat, moderation and voting. The tests cover individual mechanics and complete sessions. They cannot prove identical behaviour for every layout, frame sequence or combination of entities.

A world processor can replace earlier buildings and make the update loop revisit the same entries. Oxide limits each building pass to the initial number of buildings eligible for updates plus one extra visit per map cell. A processor that keeps rewriting the same positions can reach that limit. See the [cursor regression](src/logic/tests/processor/edits.rs).

### Gaps — Serpulo

Order-sensitive decisions can differ, including a router placed between existing neighbours. See [gaps.md](gaps.md) for specific cases and their regression tests.

### Gaps — Erekir

The server models ducts, heat, drilling, fabricators, assemblers, drones, payloads and combat. Each entry in the [unit inventory](src/game/unit_inventory.tsv) describes the tested paths. The [comparison guide](navigation.md#unit-inventory-evidence) lists what was verified for controllers, missiles and support units. Off-map production and sector recovery still have [limits](gaps.md#campaign-transitions).

## Out of scope

The server accepts vanilla clients and rejects incompatible mod lists. Java plugins, custom client packets, a mod event bus and custom asset streaming are outside the supported surface.

## Tools

- [Compatibility targets](compat/current.toml) and [content tables](src/game/) define builds and game data.
- [Client tests](tools/smoke/) exercise the running server. [JAR probes](tools/inspect/) read fixtures and execute reference behaviour.
- The [benchmark](benchmark.md) compares both headless releases with Oxide on the same terrain, player inputs and snapshot interval. It covers construction on Archipelago and Domain, flight with up to 100 clients and 30-minute sessions with 32 players. At 100 builders on Archipelago with 160.9, Oxide averaged 58.60 TPS and 20.4 MiB of server memory. Java averaged 52.19 TPS and 216.6 MiB. Oxide sent 5.1% more data to clients. These figures come from a sandbox on loopback with automatic waves off.

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) and [ARCHITECTURE.md](ARCHITECTURE.md). Keep original assets and JARs local and include reproducible evidence for changes to multiplayer behaviour.

---

# Español

**Oxide** es un servidor independiente para el multijugador de Mindustry, escrito en Rust. Los clientes oficiales **160.9 y 160.5 pueden jugar en la misma partida** sin instalar modificaciones. El servidor calcula la simulación, valida las acciones y envía el estado del mundo a cada cliente.

## Ejecutar el servidor

Instala Rust estable, un compilador de C y los archivos de desarrollo de zlib. Desde la raíz del repositorio, inicia una partida de supervivencia.

```bash
cargo run --release --locked -- --no-tui --port 6567 --save-file world-delta.json
```

Cuando aparezca `Headless Console Ready`, abre **Jugar → Unirse a partida → Añadir servidor** e introduce `127.0.0.1:6567`. Para jugar desde otro equipo, usa la dirección del anfitrión y habilita **TCP y UDP** en el mismo puerto. Comprueba las conexiones con `status` y `players`.

El servidor usa `0.0.0.0` por defecto. Para uso local elige `--bind 127.0.0.1` o `--bind ::1`. Ambas opciones desactivan el descubrimiento multidifusión en la LAN. `config port 7123` fija el puerto para el próximo arranque o para volver a alojar una partida tras `stop`. La opción `--port` tiene prioridad durante esa ejecución. Con `--port 0` usa el puerto que se imprime al arrancar para las conexiones directas. Para el descubrimiento automático elige entre 1 y 32767 porque el cliente oficial interpreta el número con signo.

En una terminal interactiva, el panel se abre de forma automática. `--no-tui` selecciona la consola de texto y `--tui` fuerza el panel. Puedes consultar todas las opciones con `--help`. El servidor sigue activo si se cierra la entrada estándar. Usa `--start-paused` para que los jugadores entren en una partida guardada antes del primer paso de simulación y escribe `pause off` para reanudar.

Para detener el servidor usa `exit` o Ctrl+C. En Unix, el gestor de servicios también puede enviar `SIGTERM`. Oxide guarda la partida y los datos de administración al salir, incluso en pausa. Espera a que aparezca `Shutdown complete` antes de mover los archivos. Si falla el guardado final, el proceso devuelve un código de error.

### Elegir la versión

Los dos clientes anuncian la compilación **160** sin indicar el parche. Por eso la simulación se elige para todo el mundo al arrancar. El perfil predeterminado es **160.9**. Para conservar el comportamiento de **160.5**, usa el mismo ejecutable con esta opción.

```bash
cargo run --release --locked -- --simulation-version 160.5 --save-file world-legacy.json
```

Ambos clientes pueden entrar con cualquiera de los dos perfiles. Mantén `--build` en 160 para el anuncio de red. Una diferencia entre perfiles se observa al transferir uno de varios núcleos a un equipo sin núcleo. En 160.5 se comparte el almacén hasta recargar la partida. En 160.9 los recursos se reparten proporcionalmente.

El perfil también afecta a los planos de construcción y a las previsualizaciones del equipo. En los bloques giratorios, 160.5 conserva el byte de rotación recibido y 160.9 lo reduce a una de cuatro orientaciones. La misma regla se aplica a las colas de constructores y torres al cargar un MSAV.

### Mapas y partidas

En el editor puedes cambiar el suelo y los revestimientos bajo edificios existentes. Al colocar un suelo se conserva el mineral de la casilla. Si un procesador del mundo cambia el suelo con `setblock floor`, el mineral se borra. El guardado JSON recupera el orden actual de los puntos de aparición de oleadas. Al cargar un MSAV se leen en el orden del mapa.

Guarda una copia del mapa original, el punto de control y `admin-data.json` antes de actualizar. Usa un archivo de estado distinto por mapa.

```bash
cargo run --release --locked -- --map-file third_party/mindustry-maps/frontier.msav \
  --mode survival --save-file world-frontier.json
```

El servidor funciona sin una JVM. Para que la IA pueda usar los diseños originales de construcción de bases, coloca el JAR de escritorio de la versión elegida en `.cache/mindustry/` o indica su ruta mediante `--base-parts-jar`.

| Comando | Función |
|---|---|
| `help`, `version`, `status`, `players` | Consultar los comandos, la versión y los jugadores |
| `maps all`, `maps custom`, `maps default` | Consultar los mapas disponibles, los de `maps/` o los de la instalación |
| `host <mapa> <modo>`, `nextmap <mapa>` | Empezar una partida ahora o elegir el mapa de la próxima ronda |
| `mode sandbox`, `mode survival` | Cambiar de modo. También se admiten `attack`, `pvp` y `editor` |
| `rules add coreCapture true` | Entregar el núcleo destruido al último equipo atacante. Sin atacante, el núcleo queda neutral. |
| `rules add teams {1:{buildSpeedMultiplier:1.5}}` | Sustituir todas las reglas de equipo. Para cambiar solo este campo, usa `rules teams {1:{buildSpeedMultiplier:1.5}}`. Los archivos de administración antiguos conservan los cambios parciales. |
| `pause on`, `pause off`, `runwave` | Pausar, reanudar o lanzar una oleada |
| `save antes`, `load antes` | Guardar o restaurar un punto de control de Oxide |
| `save-msav antes`, `load-msav antes` | Exportar o reanudar una partida nativa de Mindustry |
| `saves` | Consultar las partidas disponibles |
| `config startCommands config motd Bienvenido,config autoPause true` | Ejecutar comandos en orden al arrancar, sin espacio tras la coma. Borrar con `config startCommands default` |
| `name-ban add ^bot(?![a-z])` | Rechazar nombres que empiezan por `bot` salvo que siga una letra ASCII. Retirar el filtro con `name-ban remove ^bot(?![a-z])`. |
| `name-ban add ^([a-z]+)-\1$` | Rechazar una palabra repetida, como `Blue-blue`. Consulta los [límites de los filtros de nombre](gaps.md#console-name-filters). |
| `config autoPause true` | Pausar al salir el último jugador confirmado |
| `config autosave true`, `config autosaveAmount 10`, `config autosaveSpacing 300` | Rotar guardados nativos cada 300 segundos de partida |
| `config motd Bienvenido`, `config showConnectMessages false` | Configurar un saludo privado u ocultar los avisos públicos de conexión |

Un servidor dedicado nuevo arranca con `shuffle custom`. Elige los mapas personalizados instalados y recurre a los integrados si no encuentra ninguno. Usa `shuffle all` para combinar ambos grupos. Los archivos de administración existentes conservan su rotación. Con un JAR local del perfil (`--campaign-jar` o la caché), el grupo predeterminado contiene los 18 mapas multijugador registrados. Usa `host Molten_Lake survival` o una ruta. `host` sin argumentos elige un mapa de supervivencia del grupo configurado y conserva el `nextmap` pendiente. El descubrimiento anuncia el título del editor. El mundo integrado histórico conserva la clave de guardado `maze` y anuncia `Wasteland`.

Con `shuffle none`, el mapa pendiente de `nextmap` se juega una vez. Al terminar una partida sin otro mapa pendiente, el servidor dedicado desconecta a los jugadores y libera los puertos. Para reabrirlo, usa `host` con el nombre de un mapa. Las rotaciones secuenciales anteriores se mantienen hasta que un operador cambie el ajuste de `shuffle`. En campaña, el servidor queda a la espera de una orden de sector tras una derrota.

Usa `reloadmaps` para actualizar la rotación. `nextmap` sin argumentos cambia de mapa de inmediato. Los nombres de partida admiten hasta 64 letras ASCII, dígitos, guiones o guiones bajos. `saves` incluye ambos formatos junto al archivo de control configurado.

Con `--save-file world-delta.json`, estos ejemplos crean `world-delta-antes.json` y `world-delta-antes.msav`. Oxide lee las revisiones JSON 1 a 15 y escribe la 15. La exportación nativa usa Save13. Usa `--map-file` para empezar desde el mapa y `load-msav` para recuperar una partida en marcha, con sus reglas y temporizadores.

Una ranura JSON nueva puede recuperar otro mapa con sus dimensiones y modo. `load` desconecta a los jugadores después de guardar el cambio. Para ranuras antiguas sin base identificada, elige antes el mapa original.

Después de una rotación, reinicia con el mismo `--save-file` y catálogo de mapas. La revisión 15 registra el modo, el número de bytes y el CRC32 del MSAV base. Al arrancar con `--map-file`, reanudar un MSAV o cambiar en caliente a un archivo externo, Oxide guarda el mapa base junto al JSON en `match-bases/`. En los reinicios, omite `--map-file` para que Oxide elija el mapa guardado. Si vuelves a indicar un archivo, su contenido debe coincidir con la partida. **Conserva este directorio con las partidas JSON**, incluidas las antiguas. Oxide mantiene esas copias. Los binarios anteriores ignoran el nuevo campo y pueden necesitar que elijas el mapa manualmente.

`stop` cierra las conexiones y libera TCP y UDP. El próximo `host`, `nextmap` o comando de carga intenta abrir el puerto configurado. Si indicaste `--port`, se mantiene ese puerto, incluido el asignado con `--port 0`. Si uno de los dos protocolos está ocupado, se conservan la partida y el siguiente mapa de la cola.

Con `unitPayloadUpdate`, una fábrica transportada por un Oct puede seguir haciendo referencia a una unidad que ya soltó. Usa JSON para conservar ese vínculo al reiniciar. Al cargar un MSAV, Oxide y las dos versiones oficiales leen por separado al pasajero y a la unidad activa. Si subes el límite de unidades después de cargarlo, puede salir una segunda unidad.

El guardado JSON admite hasta 50.000 unidades de primer nivel y 50.000 perfiles de jugador. Los perfiles incluyen a los visitantes anteriores. Las versiones antiguas de Oxide no pueden abrir guardados con más de 4.096 unidades o 1.024 perfiles. En MSAV y en la transferencia inicial del mundo, las unidades, los incendios, los charcos, el clima y las cargas en vuelo comparten el límite de 50.000 entidades. Si falla el guardado, se conserva el archivo anterior.

La rotación nativa viene desactivada. Al activarla, la primera actualización tras la carga ya puede guardar. Para elegir un archivo de `saves`, usa `load-msav auto/<archivo>.msav`. En ambas versiones oficiales, `loadautosave` selecciona la fecha de modificación **más antigua**, con posibles empates por redondeo. Oxide conserva esa selección. En campañas gestionadas o si faltan guardados automáticos nativos, recurre al archivo JSON `autosave1`. Consulta las [pruebas de recuperación](navigation.md#administration-and-sessions).

`config <clave> default` restaura el valor oficial. Por ejemplo, `config snapshotInterval default` selecciona 200 ms. Una instalación nueva de Oxide usa 50 ms.

Los registros locales se guardan en `logs/log-N.txt`. El servidor cambia de archivo en la primera escritura después de superar `config maxLogLength` bytes (5 MiB por defecto). Usa `config logging off` para dejar de escribir archivos y `config debug true` para ver más detalles. Los filtros explícitos de `RUST_LOG` tienen prioridad.

`config socketInput true` activa una consola TCP local para un operador en `localhost:6859`. Ajusta `socketInputAddress` y `socketInputPort` antes de activarla. **Cualquier proceso local que se conecte obtiene todos los permisos de consola sin contraseña.** Solo se admiten direcciones de bucle local. Mantén esta opción desactivada en equipos compartidos.

Usa `playerlimit 12` para fijar un límite positivo y `playerlimit off`
para quitarlo. En versiones anteriores de Oxide, `playerlimit 0`
también eliminaba el límite. Como en la consola oficial, el cero y los
valores que desbordan un entero de 32 bits dejan el límite actual intacto.
Los límites guardados siguen siendo válidos, incluido el cero para permitir
la entrada sin límite de jugadores.

Con `config whitelist true` solo entran los clientes de la lista blanca.
`config allowCustomClients true` admite además otras etiquetas de versión
y el número de compilación personalizado `-1`. Está desactivado por defecto.
Sigue siendo necesario usar el protocolo compatible y contenido vanilla.

Los permisos administrativos y las entradas de la lista blanca de instalaciones anteriores pueden contener solo un UUID. La primera conexión admitida asocia cada permiso pendiente a la huella del identificador que el cliente usa en ese servidor. Revisa los permisos antiguos antes de abrir el acceso a otros jugadores.

Por defecto, un identificador de paquete sin registrar cierra la conexión
TCP. Un datagrama UDP inválido se descarta y la conexión sigue abierta.
`config strict false` conserva la política anterior de registrar el aviso y
omitir paquetes desconocidos bien formados. También relaja los controles de
conexiones duplicadas, movimiento y validación de contenido. Al reiniciar,
la verificación de posición respeta la política de conexión guardada.
El primer paquete de movimiento dispone de 16 ms. Los dos clientes
compatibles usan identificadores registrados.

### Campañas administradas por el servidor

Usa un archivo de guardado propio para la campaña. Para disponer de todos
los mapas y diseños de ruinas, descarga el JAR de escritorio de la versión
elegida. Oxide lo lee como archivo ZIP. Para jugar con 160.5, añade
`--previous` a la descarga y `--simulation-version 160.5` al arranque, y
cambia el nombre del archivo a `160.5.jar`.

```sh
python3 tools/fetch_current_mindustry.py --output-dir .cache/mindustry
cargo run --release --locked -- --no-tui --save-file campaign.json --campaign-jar .cache/mindustry/160.9.jar
```

En la consola del servidor, usa `campaign play groundZero` para empezar
en Serpulo o `campaign play onset` para Erekir. Consulta el progreso con
`campaign status`. El servidor administra la campaña y comunica a los
clientes los objetivos, las investigaciones y los cambios de mapa.
El informe muestra las capturas, derrotas, oleadas, construcciones,
unidades producidas y bajas por planeta. Los totales empiezan a contar
al registrar los eventos. Los sectores existentes conservan sus cifras
individuales de capturas y derrotas.

| Comando | Función |
|---|---|
| `campaign play <sector>` | Visitar una base o abrir directamente un sector disponible. Se comprueban los desbloqueos y los escudos. |
| `campaign research conveyor` | Invertir materiales en una investigación disponible. Se conservan los pagos parciales. |
| `campaign launch frozenForest copper=126 lead=45` | Pagar el núcleo y la carga desde una base apta cuando el destino esté desbloqueado. |
| `campaign export groundZero` | Elegir un destino de transporte en el mismo planeta. Se puede usar `campaign pads modern` o `campaign pads legacy`. |
| `campaign rules difficulty hard` | Cambiar la dificultad del planeta activo. |

Se aceptan nombres y direcciones como `serpulo-12`. Además de los 95
mapas predefinidos entre ambos planetas, Serpulo tiene 194 sectores
generados. Para lanzar a uno de ellos hace falta una base vecina capturada
con un núcleo Foundation o Nucleus. Erekir usa sus rutas predefinidas.
El comando habitual `host` inicia una partida independiente.

**Guarda juntos el JSON, las partidas con nombre, la carpeta contigua
`campaign-sectors/` y `admin-data.json`.** Para reanudar el sector activo,
arranca con los mismos argumentos y sin indicar un mapa. Cada MSAV guarda
un mundo. El JSON conserva los inventarios de otros sectores, las
investigaciones y las rutas. Las partidas anteriores pueden seguir usando
versiones anteriores de los MSAV. Al reiniciar el servidor se reconstruye
el historial de producción de 60 segundos a partir de las medias guardadas.
Al cargar una partida con nombre se conservan las muestras individuales.
Si un almacén enlazado recibe más de lo que admite el núcleo, el JSON
conserva el excedente. Una entrega o un pago puede reducir el saldo de
ese material hasta el límite. Al volver al sector, el límite se aplica
a todos los materiales.

## Verificar los dos clientes

Con Python 3.11 o posterior y JDK 17, sigue [los comandos de verificación](#verify). Las pruebas descargan los JAR oficiales fijados en [compat/current.toml](compat/current.toml) y validan su identidad. Los dos clientes se conectan por TCP y UDP. El de 160.9 construye y el de 160.5 desmonta. Los dos deben informar `SMOKE_OK mixed`. La prueba de recuperación intenta cargar un archivo truncado y comprueba que se pueden restaurar partidas sin reconectar. Cada ejecución conserva sus registros en la carpeta de prueba indicada bajo `target/`.

## Estado de la versión alfa

La simulación cubre minería, producción, transporte, energía, construcción, control de unidades, procesadores lógicos, oleadas y combate. También hay chat, moderación y votaciones. Las pruebas comparan mecánicas concretas y partidas completas. Pueden quedar diferencias en combinaciones de entidades, órdenes de actualización y tiempos de fotograma.

Un procesador de mundo puede sustituir edificios ya actualizados y hacer que se vuelvan a visitar durante el mismo tick. Para que el tick pueda terminar, Oxide limita cada pasada al número inicial de edificios que admiten actualizaciones más una visita adicional por celda del mapa. La [prueba de regresión](src/logic/tests/processor/edits.rs) reproduce un ciclo de sustituciones.

Al colocar un enrutador entre vecinos ya existentes, el orden de salida puede diferir del elegido por la JVM. La [tabla de unidades](src/game/unit_inventory.tsv) y las [comparaciones reproducibles](navigation.md#unit-inventory-evidence) acotan la cobertura de controladores, misiles y unidades de apoyo. Quedan casos por verificar en la producción de sectores inactivos y la recuperación de bases. Los clientes con listas de mods incompatibles se rechazan. Los plugins Java, los paquetes personalizados y la distribución de recursos de mods quedan fuera del alcance.

Consulta [gaps.md](gaps.md) para ver las diferencias localizadas. La [prueba de rendimiento](benchmark.md) compara Oxide con ambas versiones oficiales. Incluye construcción en Archipelago y Domain, vuelo con hasta 100 clientes y sesiones de 30 minutos con 32 jugadores. En Archipelago con 100 constructores y 160.9, Oxide promedió 58,60 TPS y 20,4 MiB de memoria del servidor. Java promedió 52,19 TPS y 216,6 MiB. Oxide envió un 5,1 % más de datos a los clientes. Las pruebas se hicieron en modo sandbox, con conexiones locales y sin oleadas automáticas.

## Contribuir

Consulta [CONTRIBUTING.md](CONTRIBUTING.md) y [ARCHITECTURE.md](ARCHITECTURE.md). Conserva los recursos originales y los JAR fuera del repositorio e incluye pruebas reproducibles de los cambios.
