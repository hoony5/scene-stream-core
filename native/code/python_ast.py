"""Read one explicitly selected Python file; emit only bounded AST topology."""
import argparse
import ast
import json
import os
import pathlib
import stat
import sys


def read_source(root, relative):
    parts = pathlib.PurePosixPath(relative).parts
    if not parts or any(x in ("/", "..", ".") for x in parts):
        raise ValueError("relative path required")
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_DIRECTORY
    fd = os.open(root, flags)
    try:
        for part in parts[:-1]:
            child = os.open(part, flags, dir_fd=fd)
            os.close(fd)
            fd = child
        file_fd = os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd)
        with os.fdopen(file_fd, "rb") as f:
            if not stat.S_ISREG(os.fstat(f.fileno()).st_mode):
                raise ValueError("regular file required")
            data = f.read(65537)
            if len(data) > 65536:
                raise ValueError("source bound")
            return data
    finally:
        os.close(fd)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("root")
    p.add_argument("relative")
    p.add_argument("epoch", type=int)
    args = p.parse_args()
    if not 0 < args.epoch < 2**64:
        raise ValueError("epoch")
    tree = ast.parse(read_source(args.root, args.relative))
    queue = [(tree, None)]
    changes = []
    for i, (node, parent) in enumerate(queue, 1):
        changes.append({"id": i, "parent": parent, "version": 1})
        for child in ast.iter_child_nodes(node):
            if len(queue) >= 256:
                raise ValueError("AST bound")
            queue.append((child, i))
    print(json.dumps({"explore": {"op": "observe", "source": "ast", "epoch": args.epoch,
                                 "revision": 1, "snapshot": True, "changes": changes}}))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, SyntaxError, RecursionError):
        print("AST unavailable or input rejected", file=sys.stderr)
        sys.exit(1)
