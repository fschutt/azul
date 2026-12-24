#!/usr/bin/env python3
"""policy.py policy.xml policy-private.h: puts the policy into the header that ImageMagick reads with --enable-zero-configuration"""
import re, sys
xml = re.sub(r'<!--.*?-->', '', open(sys.argv[1]).read(), flags=re.S); h = open(sys.argv[2]).read()
text = '\n'.join('"' + l.strip().replace('\\', '\\\\').replace('"', '\\"') + '"' for l in xml.splitlines() if l.strip())
new, n = re.subn(r'(\*ZeroConfigurationPolicy = ).*?(\n#endif)', lambda m: m.group(1) + '\\\n' + text + ';' + m.group(2), h, count=1, flags=re.S)
if n != 1: sys.exit('policy-private.h has another shape')
open(sys.argv[2], 'w').write(new)
