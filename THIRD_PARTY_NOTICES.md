# Third-Party Notices

This project (**Lutra / 小水獭输入法**) source code is licensed under the **MIT License** (see [LICENSE](LICENSE)).

Prebuilt distribution packages (`lutra-windows-x64-portable.zip`) may include a compiled binary dictionary file (`lutra.ltrd`) derived from the following open-source project:

## rime-ice (雾凇拼音)

- **Repository**: https://github.com/iDvel/rime-ice
- **Files used**: `cn_dicts/8105.dict.yaml`, `cn_dicts/base.dict.yaml`
- **License**: GNU General Public License v3.0 (GPL-3.0)
- **Full license text**: https://www.gnu.org/licenses/gpl-3.0.txt

The `rime-ice` dictionary source files are not committed to this repository; they are fetched at build time by `scripts/build-rime-ice-dict.sh` / `scripts/build-rime-ice-dict.ps1` and compiled into `lutra.ltrd` using `lutra-dict-builder`.

If you redistribute a compiled `lutra.ltrd` derived from `rime-ice`, please comply with the terms of GPL-3.0 by preserving this notice, providing a copy of GPL-3.0, and making the corresponding source dictionary files available.
