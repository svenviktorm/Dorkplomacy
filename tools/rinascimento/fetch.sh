#!/bin/sh
# Downloads vDiplomacy's Rinascimento files, which build.py turns into
# variants/rinascimento:
#
#     tools/rinascimento/fetch.sh [FOLDER]      (default: tools/rinascimento/vdiplomacy)
#     python3 -I tools/rinascimento/build.py tools/rinascimento/vdiplomacy
#
# The files are (C) 2011 Emmanuele Ravaioli / Oliver Auth, under the GNU
# Affero General Public License version 3 or later.
set -eu

out=${1:-"$(dirname "$0")/vdiplomacy"}
repo=https://raw.githubusercontent.com/Sleepcap/vDiplomacy/master
base=$repo/variants/Rinascimento
mkdir -p "$out/resources"

get() {
    echo "$2"
    curl -fsSL --retry 2 -o "$out/$2" "$1"
}
get "$base/install.php" install.php
get "$base/variant.php" variant.php
get "$base/classes/adjudicatorPreGame.php" adjudicatorPreGame.php
get "$base/classes/drawMap.php" drawMap.php
get "$base/resources/map.png" resources/map.png
get "$base/resources/mapNames.png" resources/mapNames.png
get "$repo/LICENSE" LICENSE
echo "now run: python3 -I $(dirname "$0")/build.py $out"
