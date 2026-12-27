# Contributing

<p align="center">
  <a href="#english">English</a> · <a href="#español">Español</a>
</p>

---

# English

Thanks for helping. Oxide is an independently authored Apache-2.0 server. It is **not** the official Mindustry server and is not affiliated with Anuken.

By opening a pull request you offer the change under [Apache-2.0](LICENSE) (see section 5 of LICENSE), subject to [NOTICE](NOTICE) and [THIRD_PARTY.md](THIRD_PARTY.md). Do not paste Mindustry/Arc Java into `src/`. Do not relicense files under `third_party/mindustry-maps/` (those stay GPLv3).

If a **coding agent** will touch the tree, point it at [AGENTS.md](AGENTS.md) first. Architecture rails: [ARCHITECTURE.md](ARCHITECTURE.md). Security reports: [SECURITY.md](SECURITY.md) (not a public issue).

## Setup

Use stable Rust (edition 2021). Wire and client checks also require Python 3.11+, JDK 17 and the official JARs for **160.9** and **160.5**. Keep these dependencies outside version control. Both clients use build 160. Historical harness names describe when a test was introduced.

## Validation

Choose local checks by the changed surface. This matrix does not change the gates in [CI](.github/workflows/ci.yml).

| Changed surface | Required local evidence |
|---|---|
| Markdown only | Check relative links and anchors, verify commands/symbols against their owners, keep English/Spanish claims aligned, and run `git diff --check`. No Rust/JAR run is needed unless the edit changes a technical claim that needs it. |
| Rust, runtime configuration, or build inputs | Run the Rust checks below. |
| Executable tooling | Run checks for the affected tool; add the Rust checks when the tool changes runtime or build inputs. |
| Module boundaries or concurrency | Also run the architecture and DashMap guards below. |
| `compat/`, packet IDs, wire, save or stream codecs | Also run matching fixtures and target-JAR checks; follow [minimum wire evidence](ARCHITECTURE.md#minimum-evidence-for-a-wire-change). Report only evidence actually executed. |
| Client-predicted block behaviour | Include a regression spanning **> 360 game ticks** and crossing a `BlockSnapshot`, plus a matching real-client scenario; see the [harness guide](navigation.md#client-in-the-loop-harness). |

Rust checks:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets -- --test-threads=1
git diff --check
```

Use `--test-threads=1` for Rust tests: DashMap shard collisions can hang parallel runs. Do not increase test parallelism to mask a hang.

Module/concurrency guards:

```bash
bash tools/architecture_guard.sh
cargo run --quiet --manifest-path tools/dashmap_guard/Cargo.toml -- check . --paths src,tests --deny-warnings
```

For changes to simulation, saves or the wire protocol, run [the four-JAR comparison](navigation.md#compatibility-evidence) locally in sequence. [The client harness](navigation.md#client-in-the-loop-harness) lists live tests and their success markers. Exercise both simulation profiles for gameplay changes. Report each check as passed, failed or skipped with its reason. Fix failures caused by your change and rerun the affected checks.

## What we want

- Fixes and small, reviewable features on the **documented multiplayer scope** (vanilla 160.9 and 160.5 clients).
- Tests that fail without the change when behaviour is involved.
- Update README for product limitations and [gaps.md](gaps.md) for located divergences. Remove a closed gap rather than keeping a changelog.

## What we do not want

- Mods, plugins, custom packets, or an event bus.
- Drive-by refactors, new doc novels, or “while I was here” dependency bumps.
- Guessed packet layouts. IDs and field widths come from `compat/` + the target JAR.
- CI skipped or clippy allowed to go green.

## Pull requests

Open against **`main`**. Keep one concern per PR.

Use the PR template. The useful parts are:

| Field | What to write |
|---|---|
| **What changed** | User-visible behaviour, then internals if needed. 2–8 lines is enough. |
| **Why** | Bug, gap, or issue link. |
| **Tests** | Commands and outcomes, including not-run checks. For wire/save work, name the fixture or smoke. |
| **Notes** | Residual vanilla gap, or “none”. |

The required [CI](.github/workflows/ci.yml) check is `compatibility-required`. It covers format, Clippy, architecture and DashMap checks, serial Rust tests on two CPUs, comparisons against both desktop and headless releases, and live clients. Changes to compatibility data or tooling also run the pinned upstream JUnit suite.

Maintainers may ask for a smaller diff or a test rather than close the PR.

---

# Español

Gracias. Oxide es un servidor independiente bajo Apache-2.0. **No** es el servidor oficial de Mindustry ni está afiliado a Anuken.

Al abrir un PR ofreces el cambio bajo [Apache-2.0](LICENSE). No copies Java de Mindustry/Arc en `src/`. No relicencies `third_party/mindustry-maps/` (siguen GPLv3).

Si usas un **agente de código**, que lea [AGENTS.md](AGENTS.md). Arquitectura: [ARCHITECTURE.md](ARCHITECTURE.md). Fallos de seguridad: [SECURITY.md](SECURITY.md), no un issue público.

## Arranque

Usa Rust estable (edición 2021). Para validar el protocolo y los clientes también necesitas Python 3.11 o posterior, JDK 17 y los JAR oficiales de **160.9** y **160.5**. Mantén esas dependencias fuera del control de versiones. Ambos clientes anuncian la compilación 160. Algunos scripts conservan el nombre de la versión en la que se crearon.

La [matriz de validación](#validation) centraliza los comandos y cuándo ejecutarlos: documentación → enlaces, anclas, comandos y coherencia entre idiomas; runtime → fmt, clippy y suite Rust; módulos/concurrencia → guards; protocolo/save/stream → fixtures y JAR; bloques que el cliente predice → más de 360 ticks cruzando un `BlockSnapshot` y escenario con cliente real.

Usa `--test-threads=1` en los tests Rust por las colisiones de shards de DashMap. Informa resultados y verificaciones pendientes; un smoke omitido con `skip` no cuenta como aprobado. La selección local no modifica los gates de CI.

## Qué sí / qué no

Se aceptan correcciones y funciones acotadas del multijugador vanilla con 160.9 y 160.5. Incluye una prueba que falle sin el cambio. Documenta las limitaciones generales en el README y las diferencias localizadas en [gaps.md](gaps.md).

No: mods/plugins, refactors de pasada, layouts de paquetes inventados o saltarse CI para poner verde el check.

## Pull requests

Contra **`main`**. Un tema por PR. Rellena la plantilla: **qué cambió**, **por qué**, **tests** (comandos), **notas** (hueco que queda). CI tiene que pasar; no hace falta el job del JAR en local si no tocaste wire/compat.
