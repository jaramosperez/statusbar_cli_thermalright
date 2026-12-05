"""Non-blocking local IDE hook forwarders and installer."""

from statusbar.hooks.installer import (
    install_all_hooks,
    install_antigravity_hooks,
    install_claude_hooks,
    install_cursor_hooks,
    uninstall_all_hooks,
    uninstall_antigravity_hooks,
)

__all__ = [
    "install_all_hooks",
    "install_antigravity_hooks",
    "install_claude_hooks",
    "install_cursor_hooks",
    "uninstall_all_hooks",
    "uninstall_antigravity_hooks",
]
