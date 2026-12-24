# EngineNG

A desktop app that catalogs every BeamNG.drive engine and gearbox you have
installed, designs new engines from bore and stroke up, and puts any of them
into any compatible car's parts menu.

**Status: early.** The scanner, simulator and part generator are tested,
including against real community mods. Nothing has been confirmed inside the
game yet. See [docs/in-game-checks.md](docs/in-game-checks.md).

## What works

- **Catalog**: reads game and mod content (zipped or unpacked) without changing
  it. Engines, electric motors, transmissions, transfer cases, differentials.
- **Engine designer**: crank-angle simulation of airflow, combustion, heat
  loss, friction, knock, turbo and supercharger, shown as a live dyno sheet.
- **Fit to a car**: engines, and gearboxes of the same type, into other cars.
- **Build**: writes one mod, `mods/unpacked/engineng`. Deleting that folder
  undoes everything.
- **Apply to my car now**: swaps the part into the car you are driving.

Not built yet: transmission designer, drivetrain composer, transplanting
transfer cases and differentials, generated engine sounds.

## Run it

Windows builds are attached to each run of the `build` workflow. From source:

    cargo run --release -p engineng

The app looks for your game and user folders itself; Setup lets you choose
them. After the first build, restart the game once so it loads the new mod.

## How a swap works

A car's engine part mixes performance data with mounts, nodes and meshes that
fit only that car. EngineNG copies the recipient's own part under a new name,
keeps its structure, and replaces the performance data. Sub-parts that would
add the old engine's power back (turbo, ECU, intake tuning) are copied with
that data removed. The swapped engine therefore looks like the original.

## Known limits

- A designed engine's boost is baked into its torque curve, so there is no
  turbo lag, boost gauge or turbo sound. Swapped engines keep their real turbo.
- Intake tuning is a correlation, and exhaust wave tuning is not modelled, so
  very high-revving engines read low.
- Generated parts contain copies of the recipient car's part data. Fine for
  your own use; do not upload a built mod without permission from the authors.

## Layout

| Path | Contents |
| --- | --- |
| `crates/core` | Parser, scanner, simulator, transplant, mod writer |
| `crates/app` | Desktop UI (egui) |
| `mod` | In-game Lua, embedded into the app |

    cargo test --workspace
    cargo run -p engineng-core --example sim               # reference dyno sheets
    cargo run -p engineng-core --example corpus -- DIR...  # stress test on unpacked mods
