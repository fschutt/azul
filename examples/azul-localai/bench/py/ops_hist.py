#!/usr/bin/env python3
"""ops_hist.py <model.onnx>...: operator histogram (domain, op) of an ONNX graph, its inputs and outputs, without loading the weights."""
import collections, sys, onnx
for path in sys.argv[1:]:
    m = onnx.load(path, load_external_data=False)
    c = collections.Counter((n.domain or "ai.onnx", n.op_type) for n in m.graph.node)
    print("==", path, "nodes", len(m.graph.node), "opsets", {o.domain or "ai.onnx": o.version for o in m.opset_import})
    print("   ", dict(sorted(c.items(), key=lambda kv: -kv[1])))
    def sh(v):
        t = v.type.tensor_type
        return v.name, onnx.TensorProto.DataType.Name(t.elem_type), [d.dim_param or d.dim_value for d in t.shape.dim]
    ins = [sh(v) for v in m.graph.input]
    print("    inputs", len(ins), ins[:4], "...", ins[-1:] if len(ins) > 4 else "")
    outs = [sh(v) for v in m.graph.output]
    print("    outputs", len(outs), outs[:3])
