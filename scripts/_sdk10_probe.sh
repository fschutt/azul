# WIP for SDK-10, never landed: what the generated bindings of Haskell, OCaml and Fortran offer for the Sync SDK classes.
set -u
C=target/codegen
{
  echo "## tree"; find "$C" -maxdepth 2 | sort | head -150
} > target/probe-tree.txt 2>&1
{
  H="$C/haskell"
  echo "## who defines storageObjectInfoVecToList"; grep -rn "storageObjectInfoVecToList" "$H" | head -8
  echo "## the raw record of StorageObjectInfo"; grep -rn -A12 "^data AzStorageObjectInfo\b" "$H" | head -40
  echo "## the module of the class"; f=$(find "$H" -name StorageObjectInfo.hs | head -1); echo "$f"; sed -n 1,50p "$f"
  echo "## getPath, getSize"; grep -n "getPath\|getSize" -B1 -A8 "$f" | head -50
  echo "## SyncError"; f=$(find "$H" -name SyncError.hs | head -1); echo "$f"; sed -n 1,50p "$f"
  echo "## the Azul module"; f=$(find "$H" -name Azul.hs | head -1); echo "$f"; grep -n "^module\|^import\|^  [(,]" "$f" | head -40
  echo "## the items of a Vec"; grep -rn "VecToList ::" "$H" | head -5
  echo "## SyncClient"; f=$(find "$H" -name SyncClient.hs | head -1); grep -n "connect\|openSpace" -B1 -A3 "$f" | head -40
} > target/probe-haskell.txt 2>&1
{
  O="$C/ocaml"
  echo "## files"; ls "$O"
  echo "## StorageObjectInfo"; grep -rn "module StorageObjectInfo\b" -A40 "$O" | head -70
  echo "## StorageObjectInfoVec"; grep -rn "module StorageObjectInfoVec\b" -A40 "$O" | head -70
  echo "## SyncError"; grep -rn "module SyncError\b" -A25 "$O" | head -40
  echo "## to_list"; grep -rn "to_list" "$O" | head -12
} > target/probe-ocaml.txt 2>&1
{
  F="$C/fortran"
  echo "## files"; ls "$F"
  echo "## sync_client_t"; grep -rn "type :: sync_client_t" -A14 "$F" | head -40
  echo "## connect"; grep -rn "function sync_client_connect" -B2 -A14 "$F" | head -50
  echo "## open_space"; grep -rn "sync_client_open_space" "$F" | head -8
  echo "## try_get_ok"; grep -rn "azul_try_get_ok" "$F" | head -12
  echo "## storage_object_info_t"; grep -rn "type :: storage_object_info_t" -A16 "$F" | head -40
  echo "## vec helpers"; grep -rn "azul_vec_len\|azul_vec_get\|interface azul_vec" "$F" | head -10
  echo "## string helpers"; grep -rn "function azul_string_value\|function azul_string_take" -B1 -A3 "$F" | head -20
  echo "## result unwrap"; grep -rn "result_.*_t\b" "$F" | head -10
} > target/probe-fortran.txt 2>&1
{
  R="$C"
  echo "## ruby list"; ls "$R" | head -60
  echo "## node vec iterator"; grep -n "Symbol.iterator" -B2 -A12 "$R"/azul.js 2>/dev/null | head -50
} > target/probe-misc.txt 2>&1
