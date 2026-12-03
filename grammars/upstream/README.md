# Upstream grammar sources

The QVT BNF files and generated Tree-sitter grammar files in this directory are
snapshots from
[`michaellrowley/QVT-Grammar`](https://github.com/michaellrowley/QVT-Grammar),
commit `35d7293d70d93bb7b7c517d856dfc47ba2566af9`. The BNF files are the
upstream source of truth; `generated/` contains the output of the upstream
`scripts/generate-grammars.sh` workflow, which pins
`ts-bnf-tool 0.6.0-beta.3`.

The upstream repository had no `LICENSE` file and GitHub reported no license
for this revision. These snapshots are retained with attribution, but this
project does not grant a license to them. Confirm redistribution rights with
the rights holder before redistributing this repository or its grammar assets.
The upstream files have not been edited; Tree-sitter-specific composition
adjustments live in the separate `grammars/qvt_*` wrapper grammars.

The OCL grammar used to satisfy the QVT grammars' external OCL productions is
from [`openedges/ocl-lang`](https://github.com/openedges/ocl-lang), commit
`5b404a24a23b79c8596a9c5459f876fe1370dbf7`. Its EPL-2.0 `LICENSE` and
`NOTICE` are preserved in `grammars/ocl/`.

The build generates parser C sources under Cargo's `OUT_DIR`; generated parser
files are not checked in.
