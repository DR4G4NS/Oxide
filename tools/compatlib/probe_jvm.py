"""Launch isolated probes with optional, job-local HotSpot class sharing."""

from __future__ import annotations

import os
import zipfile
from pathlib import Path


class ProbeJvm:
    def __init__(self, classes: Path, scratch: Path | None = None):
        self.classes = classes
        self.scratch = scratch
        self.archives: dict[Path, Path] = {}
        if scratch is not None:
            # A dynamic CDS archive needs an immutable class path. Package
            # just the compiled inspectors. Keep the pinned JAR separate.
            self.classes = scratch / "inspectors.jar"
            with zipfile.ZipFile(self.classes, "x") as package:
                for file in sorted(classes.rglob("*.class")):
                    package.write(file, file.relative_to(classes))

    def command(self, artifact: Path, options: list[str], probe: str, directory: Path) -> list[str]:
        cmd = ["java", *options]
        if self.scratch is not None:
            archive = self.archives.get(artifact)
            if archive is None:
                # The first actual comparison in this JVM configuration
                # trains the archive on exit. Its results are checked too.
                archive = self.scratch / f"{len(self.archives)}.jsa"
                self.archives[artifact] = archive
                cmd.append(f"-XX:ArchiveClassesAtExit={archive}")
            elif archive.is_file():
                cmd.append(f"-XX:SharedArchiveFile={archive}")
        return [*cmd, "-cp", f"{artifact}{os.pathsep}{self.classes}", probe, str(directory)]
