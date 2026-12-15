#!/usr/bin/env python3
"""Stable dff entry point: launch the app selected by the local receipt."""

import os

_launch_trace_enabled = os.environ.get("FASTDIFF_LAUNCH_TRACE")
if _launch_trace_enabled:
    import time
    _imports_started = time.perf_counter()
    _entry_unix_ms = time.time() * 1000

import argparse
from pathlib import Path
import subprocess
import sys
import tarfile
import zipfile

# Also supports loading the entry point in the offline checks.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import runtime
import lifecycle

if _launch_trace_enabled:
    runtime.record_launch_phase("python_imports", _imports_started, started_unix_ms=_entry_unix_ms)


def is_link(value: str) -> bool:
    """Match the app's link rule: an http or https URL, scheme in any case."""
    return value[:8].lower() == "https://" or value[:7].lower() == "http://"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, prog="dff", add_help=False)
    actions = parser.add_mutually_exclusive_group()
    actions.add_argument("--help", "--h", "-h", action="store_true", help="Show this help")
    actions.add_argument("--version", "--v", action="store_true", help="Print installed app version (offline)")
    actions.add_argument("--update", action="store_true", help="Install the latest stable release")
    actions.add_argument("--uninstall", action="store_true", help="Remove this environment's installation; close fastdiff first")
    parser.add_argument("repository", nargs="?", default=None, metavar="repository-or-file")
    parser.add_argument("--file")
    parser.add_argument("--view", choices=["all", "unstaged", "staged", "unpushed"])
    parser.add_argument("--native", action="store_true")
    parser.add_argument("--theme", action="store_true", help="Enable Material icons for this window")
    # The app validates these values; forwarding them keeps one source of truth.
    parser.add_argument("--color-theme", metavar="name", help="Color theme for this window")
    parser.add_argument("--pr", metavar="number", help="Review a GitHub pull request of remote origin")
    options = parser.parse_args(argv)
    action = options.help or options.version or options.update or options.uninstall
    launch_options = (options.repository, options.file, options.view, options.color_theme, options.pr)
    if action and (any(value is not None for value in launch_options) or options.native or options.theme):
        parser.error("Lifecycle flags cannot be combined with a repository or launch options")
    if options.help:
        parser.print_help()
        return 0
    try:
        # Setup stages scripts beneath <data root>/runtimes/<version-id>/scripts.
        root = Path(__file__).absolute().parents[3]
        if options.version:
            print(runtime.installed_version(root))
            return 0
        host = runtime.host_platform()
        if options.update:
            runtime.update(host, root)
            return 0
        if options.uninstall:
            lifecycle.uninstall(host, root)
            return 0
        version = runtime.installed_version(root)
        arguments = []
        if options.file is not None:
            arguments.extend(["--file", options.file])
        if options.view is not None:
            arguments.extend(["--view", options.view])
        if options.native:
            arguments.append("--native")
        if options.theme:
            arguments.append("--theme")
        if options.color_theme is not None:
            arguments.extend(["--color-theme", options.color_theme])
        if options.pr is not None:
            arguments.extend(["--pr", options.pr])
        repository = options.repository
        if repository is not None and is_link(repository):
            # The app reads a link only before "--"; the current folder stays its clone.
            arguments.append(repository)
            repository = None
        arguments.extend(["--", repository if repository is not None else str(Path.cwd())])
        return runtime.launch(version, host, root, arguments)
    except (OSError, ValueError, TypeError, subprocess.CalledProcessError, tarfile.TarError, zipfile.BadZipFile) as error:
        guidance = "Close fastdiff before uninstalling." if options.uninstall else "Rerun the installer to repair an installation."
        print(f"fastdiff: {error}. {guidance}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
