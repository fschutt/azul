# s3.sh: the S3 server of the test beds, for `. s3.sh`: versitygw, one Go program that serves a folder. linux.sh and macos.sh start it.
# (MinIO publishes no programs and no images any more: its download page answers 410 since 2025.)
. "$(dirname "${BASH_SOURCE[0]}")/../../../libs/azci-tools/fetch.sh"

S3_USER=azdriveadmin
S3_PASS=azdrivesecret123
S3_URL=http://127.0.0.1:9000

# get_versitygw FOLDER: puts the program into the folder. The sums are those of the release page, so a file that was changed there later is refused.
get_versitygw() {
  local system sum
  case "$(uname -s)_$(uname -m)" in
    Linux_x86_64) system=Linux_x86_64 sum=15b44981a0e50e3c96eaa44c416b396a12122fe3f625e71f2db1c26cf36d508e ;;
    Linux_aarch64) system=Linux_arm64 sum=3d7f2cf798db0d50029af945a713cf0377b67a50d314b0ad3f4b0fe47970d7b6 ;;
    Darwin_arm64) system=Darwin_arm64 sum=82ac17ed41ab90feff4faf02c4e97ed9ef6bbfa5f20575171376deb54b40f6b3 ;;
    Darwin_x86_64) system=Darwin_x86_64 sum=89f9e40c397aeeff7d83d9452782a42078210df14d29cd00b1d85144eff5aa9a ;;
    *) echo "s3.sh: there is no versitygw for $(uname -s) $(uname -m)" >&2; return 1 ;;
  esac
  fetch "https://github.com/versity/versitygw/releases/download/v1.12.0/versitygw_v1.12.0_$system.tar.gz" "$sum" "$1/versitygw.tar.gz" &&
    tar -xzf "$1/versitygw.tar.gz" --strip-components=1 -C "$1"
}

# setup_s3: the server with the bucket azdrive, in $WORK. A folder of its data is a bucket, so no S3 program is needed to make one.
# The caller has `check`, `fail` and `note`.
setup_s3() {
  if ! curl -s -m 5 -o /dev/null "$S3_URL/" 2>/dev/null; then
    note "s3: versitygw v1.12.0"
    get_versitygw "$WORK" || { fail "download of versitygw"; return 1; }
    mkdir -p "$WORK/s3data/azdrive"
    ROOT_ACCESS_KEY=$S3_USER ROOT_SECRET_KEY=$S3_PASS nohup "$WORK/versitygw" --port 127.0.0.1:9000 posix "$WORK/s3data" >"$WORK/s3.log" 2>&1 &
    for _ in $(seq 1 60); do curl -s -m 5 -o /dev/null "$S3_URL/" 2>/dev/null && break; sleep 0.5; done
  fi
  check "the S3 server answers" curl -s -m 5 -o /dev/null "$S3_URL/"
  if [ -s "$WORK/s3.log" ]; then tail -3 "$WORK/s3.log" | sed 's/^/  | /'; fi
}
