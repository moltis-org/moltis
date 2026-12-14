"""Build a standalone Unix relay host with the interop workspace's locked crates."""

import argparse
import json
import pathlib
import shutil
import subprocess
import tarfile
import tempfile

SOURCE = pathlib.Path(__file__).resolve().parent
REVISION = "137fec72cbeac8459009d87b2e22e0b7b372b632"


def build(checkout, output, *, fixture=False, target=None):
    with tempfile.TemporaryDirectory(prefix="moltis-relay-") as tmp:
        root = pathlib.Path(tmp)
        archive = root / "sheprd.tar"
        subprocess.run(
            [
                "git",
                "-C",
                checkout,
                "archive",
                "-o",
                archive,
                REVISION,
                "Cargo.toml",
                "crates/sheprd-relay",
                "crates/sheprd-tunnel",
            ],
            check=True,
        )
        with tarfile.open(archive) as upstream:
            upstream.extractall(root / "sheprd", filter="data")
        manifest = (SOURCE / "Cargo.toml.in").read_text()
        for marker, crate in [
            ("@RELAY@", "sheprd-relay"),
            ("@TUNNEL@", "sheprd-tunnel"),
        ]:
            manifest = manifest.replace(
                marker, json.dumps(str(root / "sheprd/crates" / crate))
            )
        filename = "fixture.rs" if fixture else "host.rs"
        manifest = manifest.replace('path = "probe.rs"', f'path = "{filename}"')
        manifest = manifest.replace(
            '[[bin]]\nname = "moltis-relay-proof"', '[[bin]]\nname = "moltis-relay"'
        )
        (root / "Cargo.toml").write_text(manifest)
        for name in ["Cargo.lock", "host.rs", "fixture.rs"]:
            shutil.copyfile(SOURCE / name, root / name)
        wire = SOURCE.parents[1] / "crates/httpd/src/server/sheprd_wire.rs"
        shutil.copyfile(wire, root / wire.name)
        args = [
            "cargo",
            "+1.99.0",
            "build",
            "--locked",
            "--release",
            "--target-dir",
            root / "target",
        ]
        if target:
            args.extend(["--target", target])
        subprocess.run(args, cwd=root, check=True)
        output.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(root / "target" / (target or "") / "release/moltis-relay", output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path)
    parser.add_argument("--target")
    options = parser.parse_args()
    build(options.checkout, options.output, target=options.target)
