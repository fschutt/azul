#!/usr/bin/env python3
"""Landlock and the native box.

  native-box-layers.py inside
      in a step: says how many more sets of rules this process can lay on itself. The kernel takes 16 for each process, so with those of azci
      there is room for 15. Exit 0: the step is under one. 1: it is under none.
  native-box-layers.py broken|absent COMMAND...
      runs the command on a machine whose kernel answers every question about Landlock with an error, or as one that has none.
"""

import ctypes, os, struct, sys

libc = ctypes.CDLL(None, use_errno=True)
CREATE, RESTRICT = 444, 446
MOST = 16
NO_NEW_RIGHTS, FILTER = 38, 22


def inside():
    # a set that says yes to everything but the making of block devices, which nobody has a right to anyway
    handled = ctypes.c_uint64(1 << 11)
    libc.prctl(NO_NEW_RIGHTS, 1, 0, 0, 0)
    laid = 0
    for _ in range(MOST + 1):
        rules = libc.syscall(CREATE, ctypes.byref(handled), 8, 0)
        if rules < 0:
            print("the kernel takes no rules:", os.strerror(ctypes.get_errno()))
            return 1
        if libc.syscall(RESTRICT, rules, 0) != 0:
            break
        laid += 1
        os.close(rules)
    print("%d of %d more" % (laid, MOST))
    return 0 if laid == MOST - 1 else 1


def without(answer, command):
    # EINVAL, or ENOSYS as a kernel says it that was built without Landlock
    error = 0x00050000 | {"broken": 22, "absent": 38}[answer]
    steps = [(0x20, 0, 0, 0), (0x35, 0, 2, 444), (0x35, 1, 0, 447), (0x06, 0, 0, error), (0x06, 0, 0, 0x7FFF0000)]
    text = b"".join(struct.pack("HBBI", *step) for step in steps)
    held = ctypes.create_string_buffer(text, len(text))
    program = ctypes.create_string_buffer(struct.pack("HxxxxxxP", len(steps), ctypes.addressof(held)))
    if libc.prctl(NO_NEW_RIGHTS, 1, 0, 0, 0) != 0 or libc.prctl(FILTER, 2, program, 0, 0) != 0:
        sys.exit("the filter: " + os.strerror(ctypes.get_errno()))
    os.execvp(command[0], command)


if __name__ == "__main__":
    if sys.argv[1:] == ["inside"]:
        sys.exit(inside())
    if len(sys.argv) > 2 and sys.argv[1] in ("broken", "absent"):
        without(sys.argv[1], sys.argv[2:])
    sys.exit(__doc__)
