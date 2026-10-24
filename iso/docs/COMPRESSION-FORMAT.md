# Compression format

Moved to the public azul repository with the crate: `examples/azlin-compress/FORMAT.md` (the AZC1
container, the codec and transform tables, pack member records and the AZL1 version 2 object).
The crates are `examples/azlin-compress` and `examples/azlin-preflate` there; this repository
uses them by path from the azul checkout next to it (the fuzz targets in `iso/fuzz`).
