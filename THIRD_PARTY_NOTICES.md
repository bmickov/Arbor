# Third-party notices

Arbor's own code is under the [GNU General Public License, version 3 or
later](LICENSE). The app is built with,
and its installers include, the following third-party software, each under
its own license.

## Fonts (SIL Open Font License 1.1)

Both fonts are bundled with the app via [Fontsource](https://fontsource.org).

- **Atkinson Hyperlegible Next**: Copyright 2020-2024 The Atkinson Hyperlegible
  Next Project Authors (https://github.com/googlefonts/atkinson-hyperlegible-next)
- **Commit Mono**: Copyright (c) 2023 Eigil Nikolajsen (https://commitmono.com)

```
This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
http://scripts.sil.org/OFL


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```

## Libraries compiled into the app

| Library | License |
| --- | --- |
| [libgit2](https://libgit2.org) (via the `git2` crate) | GPL-2.0 with the libgit2 linking exception, which allows linking it into programs under any license |
| [libssh2](https://libssh2.org) | BSD-3-Clause |
| [OpenSSL](https://www.openssl.org) (built into the macOS app; Linux and the BSDs use the system copy) | Apache-2.0 |
| [zlib](https://zlib.net) | Zlib |
| [Tauri](https://tauri.app), wry, tao and their plugins | MIT or Apache-2.0 |
| [Svelte](https://svelte.dev) | MIT |
| Other Rust crates (see `src-tauri/Cargo.lock`) | Mostly MIT and/or Apache-2.0 |

To list every Rust dependency with its license, run
`cargo install cargo-license && cd src-tauri && cargo license`; for the web UI,
`npx license-checker --production`.

## Libraries in the snap

The snap (`snap/snapcraft.yaml`) also contains Ubuntu 22.04's builds of GTK,
WebKitGTK, Mesa and the libraries they use, each under its own license
(mostly LGPL-2.1-or-later, MIT and BSD). Their copyright files are in the
snap, in `/snap/arbor/current/usr/share/doc`.
