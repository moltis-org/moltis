"""Offline tests for the desktop pin helper: python3 scripts/test-desktop-moonframe.py."""

import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('pins', Path(__file__).with_name('desktop-moonframe.py'))
pins = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pins)
OLD, NEW = 'a' * 40, 'b' * 40


class PinTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.enterContext(patch.object(pins, 'DESKTOP', self.root))
        self.manifest = self.root / 'Cargo.toml'
        self.lock = self.root / 'Cargo.lock'
        self.text = f'''[workspace.dependencies]
moonbase = {{ git = "{pins.REMOTE}", rev = "{OLD}" }}
moonframe = {{ features = ["chat"], git = "{pins.REMOTE}", rev = "{OLD}" }}
moonframe-frames = {{ git = "{pins.REMOTE}", rev = "{OLD}" }}
other = {{ git = "https://example.org/other", rev = "{OLD}" }}
'''
        self.manifest.write_text(self.text)
        self.lock.write_text('original')

    def test_branch_update_promotes_only_validated_lock(self):
        def validate(command, **kwargs):
            self.assertEqual(kwargs['cwd'], self.root)
            self.assertEqual(self.lock.read_text(), 'original')
            candidate = next(self.root.glob('*/Cargo.lock'))
            if 'fetch' in command:
                candidate.write_text('updated')
            else:
                self.assertIn('--locked', command)
                self.assertIn('knowledge_', command)
                self.assertEqual(candidate.read_text(), 'updated')

        with patch.object(subprocess, 'check_output', return_value=f'{NEW}\trefs/heads/main\n'), \
                patch.object(subprocess, 'run', side_effect=validate) as run:
            pins.update('main')
        self.assertEqual(run.call_count, 2)
        self.assertEqual(self.manifest.read_text(), self.text.replace(OLD, NEW, len(pins.CRATES)))
        self.assertEqual(self.lock.read_text(), 'updated')

    def test_failure_restores_both_files(self):
        with patch.object(subprocess, 'run', side_effect=[None, subprocess.CalledProcessError(1, 'cargo')]):
            with self.assertRaises(subprocess.CalledProcessError):
                pins.update(NEW)
        self.assertEqual(self.manifest.read_text(), self.text)
        self.assertEqual(self.lock.read_text(), 'original')

    def test_rejects_divergent_pins_and_untrusted_refs(self):
        with self.assertRaises(ValueError):
            pins.repin(self.text.replace(OLD, NEW, 1), OLD)
        with self.assertRaises(ValueError):
            pins.revision('main; false')

    def test_local_patches_all_crates_without_touching_tracked_lock(self):
        checkout = self.root / 'Moonframe checkout'
        for path in pins.CRATES.values():
            (checkout / path).mkdir(parents=True)
            (checkout / path / 'Cargo.toml').touch()
        with patch.object(subprocess, 'run') as run:
            pins.local(checkout, 'test')
        command = run.call_args.args[0]
        for crate in pins.CRATES:
            self.assertTrue(any(f'.{crate}.path=' in arg for arg in command))
        self.assertTrue(any('moonframe-local/Cargo.lock' in arg for arg in command))
        self.assertEqual(self.lock.read_text(), 'original')
        self.assertEqual(self.manifest.read_text(), self.text)


if __name__ == '__main__':
    unittest.main()
