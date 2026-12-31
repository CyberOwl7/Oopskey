# What Oopskey is made from

Oopskey itself is under the [GNU General Public License, version 3](LICENSE). These parts come from others.

| Part | Where it comes from | License |
| --- | --- | --- |
| Engine and networks | [Flickwort](https://github.com/CyberOwl7/Flickwort) | GPL 3.0 |
| German word list | [igerman98](https://www.j3e.de/ispell/igerman98/), Copyright (C) 1999-2016 Björn Jacke | GPL 3.0 |
| English word list | [SCOWL](http://wordlist.aspell.net/), Copyright 2000-2011 Kevin Atkinson and others | [SCOWL's own terms](vendor/flickwort/app/src/main/assets/licenses/scowl.txt) |
| How common words are | [wordfreq](https://github.com/rspeer/wordfreq), Copyright (C) 2022 Robyn Speer, changed for Flickwort | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| Texts that the networks learned from | Tatoeba, Common Pile, German Commons and others, named in [context.txt](vendor/flickwort/app/src/main/assets/licenses/context.txt) | Named there |
| Most of the known mistakes | The rules of [LanguageTool](https://github.com/languagetool-org/languagetool), Copyright (C) Daniel Naber and others, and of [Harper](https://github.com/Automattic/harper) by Automattic and its contributors. Turned into lists of words, with some left out, as [mistakes.txt](vendor/flickwort/app/src/main/assets/licenses/mistakes.txt) says | LGPL 2.1 or later, used under GPL 3.0, and [Apache 2.0](vendor/flickwort/app/src/main/assets/licenses/apache.txt) |
| Rust libraries | Named with their versions in [Cargo.lock](Cargo.lock) | MIT or Apache 2.0, one also Unicode 3.0 |

The full notices for the word data are in [Flickwort's license folder](vendor/flickwort/app/src/main/assets/licenses). Every download of Oopskey has a copy of them in its `licenses` folder.
