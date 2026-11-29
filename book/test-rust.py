#!/usr/bin/env python3
"""Build the library and give mdBook the paths of its fresh Cargo artifacts."""

import json
import subprocess
from pathlib import Path

build = subprocess.run(
    ["cargo", "build", "--lib", "--message-format=json"],
    check=True,
    stdout=subprocess.PIPE,
    text=True,
)
artifacts = (json.loads(line) for line in build.stdout.splitlines())
library_paths = {
    Path(filename).parent
    for artifact in artifacts
    if artifact["reason"] == "compiler-artifact"
    for filename in artifact["filenames"]
    if Path(filename).suffix in {".rlib", ".rmeta", ".so", ".dylib", ".dll"}
}
if not library_paths:
    raise SystemExit("Cargo produced no library artifacts for the Rust examples.")

command = ["mdbook", "test", "book"]
for path in sorted(library_paths):
    command.extend(["-L", str(path)])
subprocess.run(command, check=True)
