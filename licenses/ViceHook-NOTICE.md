# Third-party material

ViceHook's own code is MIT ([LICENSE](LICENSE)). The binaries and the SDK also contain the material below, each
under its own licence: MinHook (in `ViceHook.dll`), names from the GTA VI NativeDB (the console and tracer's table in
`ViceHook.dll`, `sdk/inc/natives.h`, and the Lua tables `menu/luanatives.h` and `tools/natives.lua`), Lua (in
`ViceMenu.asi` and `ViceLua.asi`) and Luau (in `ViceLuau.asi`). Ship this file with `LICENSE` wherever you ship the binaries. The paths below are those of the
source repository, https://github.com/0x000NULL/vicehook: a release zip holds only `bin/`, `SDK/` (`natives.h` as
`SDK/inc/natives.h`), the installer and the documents.

## GTA VI NativeDB (CC BY 4.0)

`data/natives-1794606036.json` is the GTA VI NativeDB from
ScriptHook VI (`github.com/modpapi/scripthook-vi`, no longer online; `nativedb/db/1794606036/native_table_full.json`,
commit `505c54a`), licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)
(`data/LICENSE-nativedb`). The repository includes it unchanged.

`sdk/inc/natives.h` and `src/native_table.inc` (the console's and tracer's name table) are adapted
from it: `tools/gen_natives.py` turns each entry into a C++ wrapper and a table row.
Names, ids, argument types and confidence come from that database; ViceHook binds each id to its
handler in the running game itself. `menu/luanatives.h` (the names and signatures ViceMenu's Lua mods can call) and
`tools/natives.lua` (the same list for Lua mods' offline tests, copied into `template-lua/tools` and
`examples/garage/tools`) are made from `natives.h` by `tools/luanatives.py`.

The licence covers only the rights its contributors hold in the database. It grants nothing over
GTA VI or other Rockstar Games / Take-Two material or trademarks.

No code from ScriptHook VI is used. `docs/SPAWNING.md` cites findings from its documentation, marked
*(SHVI)* there.

## VISE's plugin headers (MIT)

`sdk/compat/vise/vise.h` is VISE's public plugin header, and `sdk/compat/shvi/shvi.h` and `version.h` the header VISE
wrote for the ScriptHook VI interface, from https://github.com/letilav0/VISE (Copyright (c) 2026 letilav0, MIT:
`sdk/compat/vise/LICENSE`, `sdk/compat/shvi/LICENSE`). ViceHook's hosts for those plugins (`src/visehost.cpp`,
`src/shvihost.cpp`) are built from them.

## gta6-mod-sdk's header (MIT)

`sdk/compat/victory/victory_mod_sdk.h` is the C ABI header of https://github.com/KillianG/gta6-mod-sdk (Copyright (c)
2026 KillianG, MIT: `sdk/compat/victory/LICENSE`). `ViceModSdk.asi` (`modsdk/modsdk.cpp`), the host for its mods, is
built from it. None of that SDK's own host code is used.

## QuickJS (MIT)

`ViceJS.asi` links [quickjs-ng](https://github.com/quickjs-ng/quickjs) v0.18.0 (Copyright (c) 2017-2026 Fabrice Bellard,
2017-2024 Charlie Gordon, 2023-2026 Ben Noordhuis and the others its LICENSE names, MIT), fetched at build time: its engine only, not its `qjs` program or
libc module.

## Roslyn (MIT)

The .NET zip ships `Microsoft.CodeAnalysis.dll` and `Microsoft.CodeAnalysis.CSharp.dll` from
[Roslyn](https://github.com/dotnet/roslyn) (Copyright (c) .NET Foundation and Contributors, MIT), unchanged, as NuGet
gives them. `ViceHook.NET.dll` compiles the C# scripts with them.

## MinHook (BSD 2-Clause)

ViceHook links [MinHook](https://github.com/TsudaKageyu/minhook) v1.3.3 by Tsuda Kageyu, fetched at
build time and compiled into `ViceHook.dll`, with the Hacker Disassembler Engine by Vyacheslav Patkov that MinHook
includes. Their licence (MinHook's `LICENSE.txt`):

```
MinHook - The Minimalistic API Hooking Library for x64/x86
Copyright (C) 2009-2017 Tsuda Kageyu.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

 1. Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.
 2. Redistributions in binary form must reproduce the above copyright
    notice, this list of conditions and the following disclaimer in the
    documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER
OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

================================================================================
Portions of this software are Copyright (c) 2008-2009, Vyacheslav Patkov.
================================================================================
Hacker Disassembler Engine 32 C
Copyright (c) 2008-2009, Vyacheslav Patkov.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

 1. Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.
 2. Redistributions in binary form must reproduce the above copyright
    notice, this list of conditions and the following disclaimer in the
    documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE REGENTS OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

-------------------------------------------------------------------------------
Hacker Disassembler Engine 64 C
Copyright (c) 2008-2009, Vyacheslav Patkov.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

 1. Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.
 2. Redistributions in binary form must reproduce the above copyright
    notice, this list of conditions and the following disclaimer in the
    documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE REGENTS OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Lua 5.4.7 (MIT)

ViceMenu.asi and ViceLua.asi contain [Lua](https://www.lua.org) 5.4.7, fetched as source at build time and compiled unchanged (as
C++); the build's `lua.exe` is the stock interpreter from the same source. Its licence:

```
Copyright (C) 1994-2024 Lua.org, PUC-Rio.

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## Luau 0.750 (MIT)

ViceLuau.asi contains [Luau](https://github.com/luau-lang/luau) 0.750 by Roblox, its VM and compiler, fetched as
source at build time and compiled unchanged. The host around it, `lua/luauhost.cpp`, is ViceHook's own. Its licence:

```
MIT License

Copyright (c) 2019-2026 Roblox Corporation
Copyright (c) 1994–2019 Lua.org, PUC-Rio.

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
of the Software, and to permit persons to whom the Software is furnished to do
so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Game

ViceHook contains no game code, data or assets. It needs your own dump of the game and
VIctory to run it. GTA VI is a trademark of
Take-Two Interactive. This project is not affiliated with Rockstar Games, Take-Two, the VIctory
authors, or the authors of Script Hook V.

## vicerpf (MIT)

The release zip's `vicerpf\` folder holds vicerpf.exe from the [vicerpf 0.4.0
release](https://github.com/0x000NULL/vicerpf/releases/tag/v0.4.0) and vicerpf_mods.dll from the [vicerpf-modloader
0.1.0 release](https://github.com/0x000NULL/vicerpf-modloader/releases/tag/v0.1.0), both by Ethan Aldrich under the
MIT licence, unchanged and checked against their SHA-256 when the release is built. vicerpf's own `LICENSE` and
`THIRD_PARTY_NOTICES.md` are beside it in that folder.

## Kerosene

The release doesn't include Kerosene. `install.bat` downloads it from
[ACDevkit's releases](https://github.com/ACDevkit/Kerosene/releases) when you pick it, checks it against the
release's `SHA256SUMS` file, and copies `Kerosene.asi` and the `Kerosene` folder unchanged. Kerosene's licence is
in its release zip.

## In-game picture reader

`src/ttpf.cpp` and `src/ttpf.h` come from [Kerosene](https://github.com/ACDevkit/Kerosene/tree/v0.13.0-alpha/src).
The native preview mappings use Kerosene's vehicle picture research and the game catalog.
The reader includes a port of [bcpack-rs](https://github.com/Ahmet-Dedeler/bcpack-rs) by Ahmet Dedeler
(used under MIT), rANS tables from Microsoft's silicon-rans and Austin Appleby's public-domain MurmurHash3.

```
MIT License

Copyright (c) 2026 ACDevkit and the Kerosene contributors (https://github.com/ACDevkit/Kerosene, https://kerosene.gg)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

```
MIT License

Copyright (c) 2026 Ahmet Dedeler

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

```
MIT License

  Copyright (c) Microsoft Corporation.

  Permission is hereby granted, free of charge, to any person obtaining a copy
  of this software and associated documentation files (the "Software"), to deal
  in the Software without restriction, including without limitation the rights
  to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
  copies of the Software, and to permit persons to whom the Software is
  furnished to do so, subject to the following conditions:

  The above copyright notice and this permission notice shall be included in all
  copies or substantial portions of the Software.

  THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
  IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
  FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
  AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
  LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
  OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
  SOFTWARE
```
