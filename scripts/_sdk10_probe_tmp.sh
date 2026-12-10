# WIP for SDK-10, never landed: what each generated binding gives for a result, a list and a struct of the SDK.
set -u
C=target/codegen
O=target/probe
mkdir -p $O
cp $C/java/SyncStatus.java $C/java/StorageObjectInfoVec.java $C/java/StorageObjectInfo.java $C/java/SyncError.java $O/ 2>&1
cp $C/haskell/src/Azul/SyncStatus.hs $C/haskell/src/Azul/StorageObjectInfoVec.hs $C/haskell/src/Azul/StorageObjectInfo.hs $O/ 2>&1
cp $C/haskell/src/Azul/Types/Storage.hs $O/haskell-types-storage.hs 2>&1
g() { out=$1; shift; grep -n -E "$@" > $O/$out 2>&1; }
# classes: the definition and what follows
d() { out=$1; file=$2; pat=$3; n=$4; { grep -n -E -A"$n" "$pat" "$file" | head -400; } > $O/$out 2>&1; }
d cpp17-syncstatus.txt $C/azul17.hpp '^class SyncStatus( |$)' 70
d cpp17-vec.txt $C/azul17.hpp '^class StorageObjectInfoVec( |$)' 90
d cpp17-result.txt $C/azul17.hpp '^class ResultStorageObjectInfoVecSyncError( |$)' 60
d cpp17-expected.txt $C/azul17.hpp 'toStdExpected' 3
d cpp03-vec.txt $C/azul03.hpp '^class StorageObjectInfoVec( |$)' 60
d cpp23-result.txt $C/azul23.hpp '^class ResultStorageObjectInfoVecSyncError( |$)' 60
d cpp20-vec.txt $C/azul20.hpp '^class StorageObjectInfoVec( |$)' 90
d kotlin.txt $C/kotlin/Azul.kt '^(open )?class (SyncStatus|StorageObjectInfoVec|StorageObjectInfo)\b' 40
d csharp.txt $C/Azul.cs '^    public (sealed |partial )?class (SyncStatus|StorageObjectInfoVec|StorageObjectInfo)\b' 50
g go.txt "SyncStatus|StorageObjectInfoVec|StorageObjectInfo\)" $C/go/wrappers.go
head -80 $O/go.txt > $O/go-head.txt; tail -n +81 $O/go.txt | head -0 > /dev/null
d pascal-vec.txt $C/azul.pas 'TStorageObjectInfoVec( |=)' 30
d pascal-syncstatus.txt $C/azul.pas '^  TSyncStatus( |=)' 40
d pascal-connect.txt $C/azul.pas 'AzTryGetOk' 8
grep -n -E "AzTryGetOk|function .*AzSyncClient_connect|azul_string_from" $C/azul.pas | head -20 > $O/pascal-helpers.txt
grep -n -i -E "link|external" $C/azul.pas | head -10 > $O/pascal-link.txt
g ocaml.txt "sync_status|SyncStatus|storage_object_info_vec|StorageObjectInfoVec" $C/ocaml/azul_api_storage.ml
head -60 $O/ocaml.txt > $O/ocaml-head.txt
grep -rn -E "to_list|of_list" $C/ocaml/azul_api.ml 2>/dev/null | head -10 > $O/ocaml-vec-helpers.txt
grep -n -E "unsigned|Unsigned|UInt64" $C/ocaml/azul_api_storage.ml | head -10 > $O/ocaml-uint.txt
ls $C/fortran > $O/fortran-files.txt
grep -n -i -E "sync_status|storage_object_info_vec|storage_object_info\b" $C/fortran/azul_api.f90 $C/fortran/azul_storage.f90 | head -60 > $O/fortran.txt
grep -n -i -E "type.*sync_client_t|class\(sync_client_t\)" $C/fortran/azul_storage.f90 | head -20 > $O/fortran-client.txt
g fortran-types.txt -i -E "type.*:: *(azsyncstatus|azstorageobjectinfo)\b|type, bind.*" $C/fortran/azul_types_storage.f90
head -40 $O/fortran-types.txt > $O/fortran-types-head.txt
g ruby.txt "class (SyncStatus|StorageObjectInfoVec)\b" $C/azul.rb
d ruby-vec.txt $C/azul.rb 'class StorageObjectInfoVec\b' 30
d lua-vec.txt $C/azul.lua 'StorageObjectInfoVec' 6
d node-vec.txt $C/node/azul.js 'class StorageObjectInfoVec' 40
d d-vec.txt $C/d/source/azul/storage.d 'struct StorageObjectInfoVec' 40
ls -la $O | head -50
echo "=== end"
