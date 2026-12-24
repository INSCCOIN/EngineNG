# In-game checks

These are assumptions about BeamNG.drive that can only be confirmed by running
it. Work through them in order; each depends on the one before.

1. **The mod loads.** Build, restart the game, open the console (`~`). There
   should be no errors mentioning `engineng`.
2. **Parts appear.** Spawn the recipient car and open the parts menu. The part
   is in the engine slot, with a name starting with `[NG]`.
3. **It runs.** Select it. The car starts, idles and drives.
4. **Torque matches.** Compare the game's torque curve with the dyno sheet.
   EngineNG assumes the game subtracts `friction` and `dynamicFriction` from
   the torque table, and adds them back when exporting. If the game reads
   consistently high by about that much, the assumption is wrong; the place to
   change is `donor_from_design` in `crates/core/src/transplant.rs`.
5. **Apply works.** Press "Apply to my car now". This edits `config.partsTree`
   and respawns, an approach used by other current mods. Refreshing changed
   files uses `jbeam/io`'s `onFileChanged`, which is an internal function. If
   changes only appear after a restart, that is the part to look at.
6. **A swap works.** Repeat with a turbocharged engine from another car. Check
   that boost builds and that no second turbo is fitted.
