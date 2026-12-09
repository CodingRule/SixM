# Third-party material in SixM

SixM's own code and documentation are under the [MIT licence](LICENSE). The items below are not SixM's own, and
their terms apply to them.

## GTA VI NativeDB (CC BY 4.0)

`crates/sixm-natives/data/natives-1794606036.tsv` and `crates/sixm-natives/data/models-1794606036.tsv` are adapted
from the GTA VI NativeDB of [ScriptHook VI](https://github.com/modpapi/scripthook-vi), licensed under
[Creative Commons Attribution 4.0 International](crates/sixm-natives/data/LICENSE-CC-BY-4.0.txt).

> GTA VI NativeDB from [ScriptHook VI](https://github.com/modpapi/scripthook-vi), licensed under
> [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Modified by the SixM project.

What SixM changed is listed in [crates/sixm-natives/data/NOTICE.md](crates/sixm-natives/data/NOTICE.md): in short,
only names, types, ids and the confidence of each name are kept, and no addresses.

These two files are compiled into `sixm-server`, `sixm-client`, `sixm-nativedb` and the `sixm` library, so this
notice and the licence text travel with every release archive.

No code from ScriptHook VI is in SixM. Its code is GPL-3.0-or-later and SixM's is MIT.

## gta6master (MIT)

Two rows of `models-1794606036.tsv` (the vehicles `annihilator` and `jetmax`) come from `data/vehicles.tsv` of
[gta6master](https://github.com/oakboat/gta6master).

> MIT License. Copyright (c) 2026 gta6master contributors.
>
> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
> documentation files (the "Software"), to deal in the Software without restriction, including without limitation
> the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to
> permit persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of
> the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
> THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
> TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

The shape of `InvokeNativeRaw` (a script passes the native's signature itself) follows gta6master's Lua API. No code
was copied.

## ScriptHook VI SDK headers (GPL-3.0-or-later): not included

`integrations/scripthook-vi/sixm_plugin.c` is SixM's own MIT-licensed source. It includes ScriptHook VI's SDK
headers, which are not in this repository. A plugin binary built from it is covered by the GPL; SixM distributes
no such binary. See [integrations/scripthook-vi/README.md](integrations/scripthook-vi/README.md).

## Projects SixM took nothing from

- [gta6-modding-sdk](https://github.com/liam-mcelhaney122/gta6-modding-sdk) has no licence, so nothing may be copied
  from it, and nothing was.
- VIctory and Sawgrass: no code, data or files.

## The game

GTA VI, its names and its marks belong to Rockstar Games and Take-Two Interactive. Model names in the catalog are
strings from the game and belong to their owners; the CC BY licence covers only the selection and the matching of
names to keys. This repository contains no game file, and nothing in it was extracted from the game by the SixM
project.
