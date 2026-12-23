#!/bin/sh
# AzDrive on the sidebar family: the scenarios of the redesign (apps/drive/e2e/redesign*.json: a file is one
# process, so a test starts where the one before it in the same file left the window, and what a file needs fresh gets a file) in a headless AzDrive, one process per file, over a Home of its own that holds the
# sample files (`--sample`). The phone's file runs with `--form phone`: a desktop window shows the phone's
# layout (the sidebar a drawer, the preview a pane at the foot).
#
#   apps/drive/scripts/e2e_redesign.sh [AzDrive binary] [file ...]
#
# The binary is the desktop QA build (`bash scripts/ci/desktop_e2e_build.sh linux AzDrive`: the shipped
# libazul plus the debug server, the e2e executor and the test hooks; the app is demo-out/apps/AzDrive-e2e-linux)
# or any AzDrive linked against such a libazul. Every take_screenshot of a scenario lands numbered in
# capture order in AZ_E2E_SHOT_DIR/<file stem> (default demo-out/azdrive-shots). The run's output of a file
# goes to AZDRIVE_E2E_LOGS (default demo-out/azdrive-e2e). Exit status: 0 when no test failed.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
bin=${1:-${AZDRIVE_BIN:-demo-out/apps/AzDrive-e2e-linux}}
[ $# -gt 0 ] && shift
if [ $# -gt 0 ]; then
    files=$*
else
    files="redesign.json redesign_quick.json redesign_phone.json redesign_sizes.json redesign_phone_sizes.json redesign_diag.json redesign_diag_phone.json cmdbar.json cmdbar_phone.json cmdbar_text_size.json links.json versions.json new_website.json"
fi
# The window's clock and its disk are fixed, so that a picture is the same in every run (apps/drive/src/outside.rs; read by a
# build with the cargo feature test-hooks only): 15 June 2026, 09:41 UTC, and a volume of 512 GB of which 320 GB are free. A
# file that a run writes shows 09:41, a file dated in a file below names the year of the fixed clock.
now=1781516460
year=2026
disk=512000000000,320000000000
shots=${AZ_E2E_SHOT_DIR:-$PWD/demo-out/azdrive-shots}
logs=${AZDRIVE_E2E_LOGS:-$PWD/demo-out/azdrive-e2e}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/azdrive-e2e-redesign.XXXXXX")
mkdir -p "$shots" "$logs"
bad=0

for file in $files; do
    stem=${file%.json}
    dir=$tmp/$stem
    mkdir -p "$dir/data" "$dir/home" "$dir/downloads" "$dir/cache" "$dir/systemp" "$shots/$stem"
    form=desktop
    case $stem in
        *phone*)
            form=phone
            # a folder of 80 files besides the sample's: the list scrolls (the selection follows)
            n=1
            while [ "$n" -le 80 ]; do
                num=$(printf '%03d' "$n")
                printf 'file %s\n' "$num" > "$dir/home/file-$num.txt"
                n=$((n + 1))
            done
            ;;
        *)
            # a text longer than the preview reads (64 KB): its banner says only the start is shown
            yes 'a line of a long text, longer than the preview reads' | head -c 300000 > "$dir/home/big.txt"
            ;;
    esac
    case $stem in
        columns*)
            # files of other days, for the Date modified column's short dates: one of this year (15 January), two of the
            # year before, one of today (the time alone); their names sort before the phone's file-NNN rows;
            # touch -t reads YYYYMMDDhhmm; the year is the fixed clock's
            last=$((year - 1))
            printf 'a,b\n1,2\n' > "$dir/home/budget.csv"
            printf 'rain all day\n' > "$dir/home/diary.txt"
            printf '# Eggs\n' > "$dir/home/eggs.md"
            printf 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==' |
                base64 -d > "$dir/home/cabin.png"
            touch -t "${year}01150955" "$dir/home/budget.csv"
            touch -t "${last}11301705" "$dir/home/diary.txt"
            touch -t "${last}06031210" "$dir/home/cabin.png"
            ;;
    esac
    case $stem in
        keys_gone*)
            # an Azlin drive whose keys are not in the keyring of this computer (an empty one)
            printf '%s' '{"format":"azul-storage.drives","version":1,"drives":[{"id":"d_k3f9","name":"Azlin Storage","location":{"kind":"s3","endpoint":"http://127.0.0.1:9","region":"us-east-1","bucket":"d-k3f9","path_style":true,"auth":{"type":"azlin","drive_id":"d_k3f9","account_url":"http://127.0.0.1:9","encrypted":true,"key_id":"00112233445566778899aabbccddeeff"}}}]}' > "$dir/drives.json"
            ;;
    esac
    log=$logs/$stem.log
    status=0
    AZ_BACKEND=headless \
    AZDRIVE_E2E_NOW="$now" \
    AZDRIVE_E2E_DISK="$disk" \
    AZ_E2E="$here/e2e/$file" \
    AZ_E2E_SHOT_DIR="$shots/$stem" \
    AZLIN_DATA="$dir/data" \
    AZLIN_CONFIG="$dir/no-azlin-config.json" \
    AZUL_DRIVES="$dir/drives.json" \
    AZDRIVE_HOME="$dir/home" \
    AZDRIVE_DOWNLOADS="$dir/downloads" \
    AZDRIVE_CACHE="$dir/cache" \
    AZDRIVE_DIALOGS=inline \
    AZDRIVE_SYNC_POLL=3600 \
    AZDRIVE_SYNC_SETTLE_MS=0 \
    TMPDIR="$dir/systemp" \
    AZ_KEYRING_FILE="$dir/keyring.json" \
        "$bin" --screen home --sample --form "$form" > "$log" 2>&1 || status=$?
    esc=$(printf '\033')
    summary=$(sed "s/${esc}\[[0-9;]*m//g" "$log" | grep '^test result:' | tail -n 1 || true)
    # the captions of the pictures, numbered as the pictures are (capture order)
    sed "s/${esc}\[[0-9;]*m//g" "$log" | sed -n 's/^.*\[e2e\] SHOT \(.*\)$/\1/p' |
        awk '{ printf "%02d %s\n", NR, $0 }' > "$shots/$stem/captions.txt"
    echo "$file (exit $status): ${summary:-no report}"
    # the phone's list follows its scroll: the selection was the rows the top edge passed over the run, and the
    # last row the follow chose is the row at the top edge of the offset it was told (a phone's rows are 48 px
    # and the folder lists 6 folders first: file-NNN is the row NNN + 5, which is the offset over 48)
    case $stem in
        redesign_phone)
            plain=$(sed "s/${esc}\[[0-9;]*m//g" "$log")
            keys=$(printf '%s\n' "$plain" | grep -a '^AZDRIVE_SELECTED 1 ' | awk '{print $3}')
            moved=$(printf '%s\n' "$keys" | sort -u | grep -c . || true)
            echo "$file: the selection was $moved different rows"
            printf '%s\n' "$keys" | uniq | tr '\n' ' ' | sed 's/^/AZDRIVE_SELECTED sequence: /'; echo
            if [ "${moved:-0}" -lt 3 ]; then
                echo "$file: the scroll moved no selection"
                bad=1
            fi
            follow=$(printf '%s\n' "$plain" | grep -a '^AZDRIVE_FOLLOW ' | tail -n 1)
            key=$(printf '%s\n' "$follow" | awk '{print $2}')
            offset=$(printf '%s\n' "$follow" | awk '{print $3}')
            echo "$file: the follow's last report: ${key:-none} at offset ${offset:-none}"
            case $key in
                file-*.txt)
                    n=${key#file-}
                    n=${n%.txt}
                    n=${n#"${n%%[!0]*}"}
                    row=$(( ${offset:-0} / 48 ))
                    if [ $((${n:-0} + 5)) -ne "$row" ] || [ "${offset:-0}" -lt 1400 ]; then
                        echo "$file: the selection is not the row at the top edge (row $row at offset ${offset:-0}, the wheel scrolled 1500 px)"
                        bad=1
                    fi
                    ;;
                *)
                    echo "$file: the follow did not end on a file of the folder"
                    bad=1
                    ;;
            esac
            ;;
    esac
    case $summary in
        *" 0 failed"*) ;;
        *) bad=1 ;;
    esac
    [ "$status" = 0 ] || bad=1
done

# what the shots are
find "$shots" -name '*.png' | sort | head -40
exit "$bad"
