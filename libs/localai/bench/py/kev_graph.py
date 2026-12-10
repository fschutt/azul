#!/usr/bin/env python3
"""kev_graph.py <model.onnx>: what the quantised matrices of the Kev graph are (bits, block size, zero points), the INT4 initialisers and the nodes after the last layer; weights are not loaded."""
import collections, sys, onnx
from onnx import helper
m = onnx.load(sys.argv[1], load_external_data=False)
g = m.graph
attrs = collections.Counter()
for n in g.node:
    if n.op_type in ("MatMulNBits", "GatherBlockQuantized"):
        a = {x.name: helper.get_attribute_value(x) for x in n.attribute}
        attrs[(n.op_type, len(n.input), tuple(sorted((k, v) for k, v in a.items() if k in ("bits", "block_size", "accuracy_level", "quantize_axis", "gather_axis"))))] += 1
print("quantised nodes (op, inputs, attributes): count")
for k, v in attrs.items():
    print("   ", k, v)
dt = collections.Counter(onnx.TensorProto.DataType.Name(i.data_type) for i in g.initializer)
print("initialiser types", dict(dt))
print("INT4/UINT4 initialisers", [(i.name, list(i.dims)) for i in g.initializer if i.data_type in (onnx.TensorProto.INT4, onnx.TensorProto.UINT4)][:6])
print("last 12 nodes")
for n in list(g.node)[-12:]:
    print("   ", n.op_type, list(n.input)[:4], "->", list(n.output))
print("first 6 nodes")
for n in list(g.node)[:6]:
    print("   ", n.op_type, list(n.input)[:4], "->", list(n.output))
