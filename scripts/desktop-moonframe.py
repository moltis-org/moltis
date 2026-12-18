"""Try a sibling Moonframe checkout or advance the desktop Moonframe pins together."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib

DESKTOP = Path(__file__).resolve().parents[1] / 'apps/desktop'
REMOTE = 'https://github.com/moonframehq/moonframe'
CRATES = {
    'moonframe': 'crates/moonframe',
    'moonframe-frames': 'crates/moonframe-frames',
    'moonbase': 'apps/moonbase/crates/moonbase',
}
TEST_ARGS = ['-p', 'moltis-desktop', '--bin', 'moltis-desktop', '--test', 'navigation',
             '--', 'knowledge_', 'replies::', 'sidebar::']


def revision(ref):
    if re.fullmatch('[0-9a-f]{40}', ref):
        return ref
    if not re.fullmatch(r'[\w./-]+', ref):
        raise ValueError('Expected a branch name or full commit SHA')
    result = subprocess.check_output(
        ['git', 'ls-remote', '--exit-code', REMOTE, f'refs/heads/{ref}'], text=True
    )
    sha, branch = result.strip().split()
    if branch != f'refs/heads/{ref}' or not re.fullmatch('[0-9a-f]{40}', sha):
        raise ValueError('Unexpected Git branch response')
    return sha


def repin(text, new):
    deps = tomllib.loads(text)['workspace']['dependencies']
    old = deps['moonframe']['rev']
    for crate in CRATES:
        if deps[crate].get('git') != REMOTE or deps[crate].get('rev') != old:
            raise ValueError('Moonframe and Moonbase must share one Git source and revision')
    # Preserve comments, features and unrelated pins, including the Sheprd protocol.
    names = '|'.join(map(re.escape, CRATES))
    pattern = rf'(?m)^((?:{names})\s*=\s*\{{[^\n]*?\brev\s*=\s*"){re.escape(old)}"'
    updated, count = re.subn(pattern, rf'\g<1>{new}"', text)
    if count != len(CRATES):
        raise ValueError('Expected inline Moonframe pins in apps/desktop/Cargo.toml')
    return old, updated


def cargo(lock, *args):
    return ['cargo', '--config', f'resolver.lockfile-path={json.dumps(str(lock), ensure_ascii=False)}', *args]


def local(root, action):
    lock = DESKTOP / 'target/moonframe-local/Cargo.lock'
    lock.parent.mkdir(parents=True, exist_ok=True)
    if not lock.exists():
        shutil.copyfile(DESKTOP / 'Cargo.lock', lock)
    command = cargo(lock)
    for crate, relative in CRATES.items():
        path = root / relative
        if not (path / 'Cargo.toml').is_file():
            raise ValueError(f'Missing {path}/Cargo.toml; set MOONFRAME_DIR to the monorepo')
        command.extend(['--config', f'patch."{REMOTE}".{crate}.path={json.dumps(str(path), ensure_ascii=False)}'])
    args = {'test': ['test', *TEST_ARGS], 'check': ['run', '--', '--no-user', '--check'], 'run': ['run']}
    subprocess.run(command + args[action], cwd=DESKTOP, check=True)


def update(ref):
    manifest = DESKTOP / 'Cargo.toml'
    lock = DESKTOP / 'Cargo.lock'
    new = revision(ref)
    original = manifest.read_bytes().decode()
    old, updated = repin(original, new)
    if old == new:
        print(f'Moonframe and Moonbase already pinned to {new}')
        return
    print(f'Review upstream changes: {REMOTE}/compare/{old}...{new}', flush=True)
    print('Moltis overrides the Library view and provider settings in apps/desktop/knowledge/.', flush=True)
    # Cargo resolves into a private lock. Publish it only after the candidate passes.
    with tempfile.TemporaryDirectory(dir=DESKTOP) as tmp:
        candidate = Path(tmp) / 'Cargo.lock'
        before = lock.read_bytes()
        candidate.write_bytes(before)
        try:
            manifest.write_bytes(updated.encode())
            subprocess.run(cargo(candidate, 'fetch'), cwd=DESKTOP, check=True)
            subprocess.run(cargo(candidate, 'test', '--locked', *TEST_ARGS), cwd=DESKTOP, check=True)
            if manifest.read_bytes() != updated.encode() or lock.read_bytes() != before:
                raise ValueError('Desktop manifest or lock changed during validation; not replacing the lock')
            candidate.replace(lock)
        except BaseException:
            if manifest.read_bytes() == updated.encode():
                manifest.write_bytes(original.encode())
            raise
    print(f'Updated Moonframe and Moonbase to {new}. Review apps/desktop/Cargo.toml and Cargo.lock.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('update').add_argument('ref', nargs='?', default='main')
    commands.add_parser('local').add_argument('action', nargs='?', default='run', choices=['run', 'check', 'test'])
    args = parser.parse_args()
    if args.command == 'update':
        update(args.ref)
    else:
        root = os.environ.get('MOONFRAME_DIR', DESKTOP.parents[2] / 'moonframe')
        local(Path(root).expanduser().resolve(), args.action)


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from error
