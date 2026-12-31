"""A folder that a script makes, and empties when it runs again.

    import own_folder
    own_folder.make_new("target/fullsim-logs")

The first run makes it and puts the file `.made-by-a-script` into it. A later run finds that file and may take the whole folder away. A folder
without the file belongs to somebody else: `--logs ~/Documents` ends the script, and every file is still there.
"""
import os
import shutil
import sys

MARK = ".made-by-a-script"


def make_new(path):
    """An empty folder at `path`. Ends the script when something is there that no script made."""
    if os.path.lexists(path) and not (os.path.isdir(path) and not os.path.islink(path) and not os.listdir(path)):
        if os.path.islink(path) or not os.path.isfile(os.path.join(path, MARK)):
            sys.exit(f"{path} is there already, and no script of ours made it. Name a new folder.")
        shutil.rmtree(path)
    os.makedirs(path, mode=0o700, exist_ok=True)
    with open(os.path.join(path, MARK), "x"):
        pass


if __name__ == "__main__":
    for name in sys.argv[1:]:
        make_new(name)
