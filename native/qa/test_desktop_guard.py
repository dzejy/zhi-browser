"""No real applications, input or desktop switches in these regression tests."""
from pathlib import Path
from types import SimpleNamespace
import os
import unittest
from unittest.mock import patch

import desktop_guard as guard
from window import Session, TMP


BACKGROUND = ('CodexQA_' + '1f' * 16, False)


class DesktopSafety(unittest.TestCase):
    def setUp(self):
        self.desktop = self.enterContext(patch.object(guard, '_desktop', return_value=('Default', True)))
        self.guest = self.enterContext(patch.object(guard, '_dedicated_guest', return_value=False))
        self.spawn = self.enterContext(patch('subprocess.Popen', side_effect=AssertionError('unsafe launch')))

    def test_main_desktop_denied_even_with_env(self):
        with patch.dict(os.environ, {'ZHI_QA_RELAUNCHED': '1', 'USERNAME': 'ZhiBrowserQA'}):
            self.assertRaises(guard.DesktopBlocked, guard.require_desktop)
            self.assertRaises(guard.DesktopBlocked, guard.run_isolated)
            self.assertRaises(guard.DesktopBlocked, guard.require_desktop, real_input=True)

    def test_non_input_desktop_rejects_global_input(self):
        self.desktop.return_value = BACKGROUND
        self.assertEqual(guard.require_desktop(), 'background')
        self.assertRaises(guard.DesktopBlocked, guard.require_desktop, real_input=True)

    def test_reject_inactive_default_and_active_qa_desktops(self):
        for state in [('Default', False), ('Winlogon', True), ('Other', False),
                      ('CodexQA_123', False), (BACKGROUND[0], True)]:
            self.desktop.return_value = state
            self.assertRaises(guard.DesktopBlocked, guard.require_desktop)

    def test_wrong_target_desktop(self):
        self.desktop.return_value = BACKGROUND
        with patch.object(guard.user, 'GetWindowThreadProcessId', return_value=123), \
                patch.object(guard.user, 'GetThreadDesktop', return_value=456), \
                patch.object(guard, '_read', return_value='Default'):
            self.assertRaises(guard.DesktopBlocked, guard.require_desktop, hwnd=789)

    def test_only_dedicated_guest_can_do_foreground_checks(self):
        self.guest.return_value = True
        self.assertEqual(guard.require_desktop(real_input=True), 'dedicated-guest')
        self.desktop.return_value = BACKGROUND
        self.assertRaises(guard.DesktopBlocked, guard.require_desktop, real_input=True)

    def test_no_session_launch_or_log_on_refusal(self):
        app = Session.__new__(Session)
        app.args = []
        self.assertRaises(guard.DesktopBlocked, app.start)
        self.desktop.return_value = BACKGROUND
        app.args = ['--qa-foreground']
        self.assertRaises(guard.DesktopBlocked, app.start)
        self.spawn.assert_not_called()

    def test_reject_changed_profile_before_launch(self):
        self.desktop.return_value = BACKGROUND
        app = Session.__new__(Session)
        app.folder = TMP.resolve() / 'fake'
        app.profile = app.folder / 'profile'
        app.bin = Path('zhi5.exe')
        app.args = [app.bin, '--profile-root=' + str(app.profile), '--profile-root=elsewhere']
        self.assertRaises(guard.DesktopBlocked, app.start)

    def test_propagate_launcher_failure_without_retry(self):
        with patch.dict(os.environ, {'ZHI_QA_RELAUNCHED': ''}), patch.object(Path, 'is_file', return_value=True), \
                patch('subprocess.run', return_value=SimpleNamespace(returncode=124)) as run:
            with self.assertRaises(SystemExit) as result:
                guard.run_isolated()
            self.assertEqual(result.exception.code, 124)
            run.assert_called_once()


if __name__ == '__main__':
    unittest.main()
