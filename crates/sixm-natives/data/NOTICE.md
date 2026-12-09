# Data in this directory

The two `.tsv` files here are **not** under SixM's MIT licence. They are adapted from the GTA VI NativeDB of
[ScriptHook VI](https://github.com/modpapi/scripthook-vi) and are licensed under
[Creative Commons Attribution 4.0 International (CC BY 4.0)](LICENSE-CC-BY-4.0.txt).

> GTA VI NativeDB from [ScriptHook VI](https://github.com/modpapi/scripthook-vi), licensed under
> [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Modified by the SixM project.

| File | Source in ScriptHook VI | What SixM changed |
|---|---|---|
| `natives-1794606036.tsv` | `nativedb/db/1794606036/natives.json` | Kept only natives that have a name. Dropped the names the NativeDB marks `guide-order-conflict` (they contradict the binary) and the natives it marks `verified-deny`. Dropped addresses, evidence and comments. Kept: id, namespace, name, parameter and return types, and the confidence of the name |
| `models-1794606036.tsv` | `nativedb/db/1794606036/names/vehicles.tsv`, `ped_models.tsv` | Kept only the model name and its 64-bit key |

Two vehicles at the end of `models-1794606036.tsv` (`annihilator`, `jetmax`) are not in ScriptHook VI's table. They
come from `data/vehicles.tsv` of [gta6master](https://github.com/oakboat/gta6master), which is MIT-licensed
(Copyright (c) 2026 gta6master contributors). The other 327 vehicles the two projects both list have identical keys.

Both describe one game build: the Xbox Series executable 1.0.2.1 (PE timestamp 1794606036). They are regenerated
with `sixm-nativedb import` and `sixm-nativedb import-models`; do not edit them by hand.

## What to know before relying on it

These points come from the NativeDB's own documentation and still apply here:

- The last column of the natives table is how sure the NativeDB is of each **name**. Nobody checked the `guide`
  names against the binary. Scripts can read it with `GetNativeInfo(name).confidence`.
- Parameter types and cell counts come from the executable. SixM's importer refuses any native whose types do not
  add up to the cell counts measured there.
- Model names are strings from the game and belong to their owners. The licence covers only the selection and the
  matching of names to keys.
- The licence grants nothing over GTA VI or any other third-party material or trademark.

Nothing here was taken from the game by the SixM project, and this directory holds no game file.
