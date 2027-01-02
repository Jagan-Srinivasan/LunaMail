import St from 'gi://St';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

const BIN = "@BIN@";

export default class LunaMail extends Extension {
    enable() {
        this._button = new PanelMenu.Button(0.5, 'LunaMail');
        this._label = new St.Label({text: '✉', y_align: 2});
        this._button.add_child(this._label);
        Main.panel.addToStatusArea(this.uuid, this._button);
        this._load();
        this._timer = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 3, () => { this._load(); return GLib.SOURCE_CONTINUE; });
    }
    // A missing program must not take the whole extension down.
    _run(args, flags) {
        try {
            return Gio.Subprocess.new([BIN, ...args], flags);
        } catch (e) {
            logError(e, `LunaMail: cannot run ${BIN}`);
            if (this._label) this._label.text = '✉ !';
            return null;
        }
    }
    _act(...args) {
        this._run(['--widget-action', ...args], Gio.SubprocessFlags.NONE);
        GLib.timeout_add(GLib.PRIORITY_DEFAULT, 450, () => { this._load(); return GLib.SOURCE_REMOVE; });
    }
    _load() {
        if (!this._button || this._loading) return;
        const proc = this._run(['--widget-json'], Gio.SubprocessFlags.STDOUT_PIPE);
        if (!proc) return;
        this._loading = true;
        proc.communicate_utf8_async(null, null, (p, res) => {
            this._loading = false;
            if (!this._button) return;
            try {
                const [, out] = p.communicate_utf8_finish(res);
                if (!out || out === this._shown) return;
                const data = JSON.parse(out);
                this._label.text = `${data.sync_running ? '↻' : '✉'} ${data.unread ?? 0}`;
                const menu = this._button.menu;
                menu.removeAll();
                this._shown = out;
                const expanded = this._expanded;
                const sync = menu.addAction(data.sync_running ? '↻ Checking mail…' : 'Check mail', () => { if (!data.sync_running) this._act('sync'); });
                sync.sensitive = !data.sync_running;
                menu.addAction('Compose', () => this._act('compose'));
                const selected = data.selected_account ?? '';
                if ((data.view_unread ?? 0) > 0)
                    menu.addAction('Clear unread', () => this._act('clear-unread', selected));
                if (data.sync_error)
                    menu.addMenuItem(new PopupMenu.PopupMenuItem(`Sync error: ${data.sync_error.slice(0, 60)}`, {reactive: false}));
                const accounts = data.accounts ?? [];
                if (accounts.length > 0) {
                    menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
                    for (const a of [{id: '', email: 'All accounts', unread: 0}, ...accounts]) {
                        const item = menu.addAction(a.unread > 0 ? `${a.email} (${a.unread})` : a.email,
                            () => this._act('select-account', a.id));
                        item.setOrnament(a.id === selected ? PopupMenu.Ornament.DOT : PopupMenu.Ornament.NONE);
                    }
                }
                menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
                for (const m of (data.items ?? []).slice(0, 10)) {
                    const sender = (m.from || 'Unknown sender').slice(0, 32);
                    const subject = (m.subject || '(No subject)').slice(0, 42);
                    const sub = new PopupMenu.PopupSubMenuMenuItem(`${m.unread ? '● ' : ''}${sender}\n${subject}`);
                    const preview = new PopupMenu.PopupMenuItem((m.body || '').slice(0, 180), {reactive: false});
                    preview.label.clutter_text.line_wrap = true;
                    preview.label.style = 'max-width: 25em;';
                    sub.menu.addMenuItem(preview);
                    sub.menu.addAction('Open', () => this._act('open', m.account, m.id));
                    sub.menu.addAction(m.unread ? 'Mark read' : 'Mark unread', () => this._act(m.unread ? 'read' : 'unread', m.account, m.id));
                    sub.menu.addAction('Archive', () => this._act('archive', m.account, m.id));
                    sub.menu.addAction('Trash', () => this._act('trash', m.account, m.id));
                    menu.addMenuItem(sub);
                    const key = `${m.account}/${m.id}`;
                    sub.menu.connect('open-state-changed', (_menu, open) => {
                        if (open) this._expanded = key;
                        else if (this._expanded === key) this._expanded = null;
                    });
                    if (expanded === key) sub.setSubmenuShown(true);
                }
            } catch (e) {
                logError(e, 'LunaMail widget refresh failed');
            }
        });
    }
    disable() {
        if (this._timer) GLib.source_remove(this._timer);
        this._button?.destroy();
        this._button = null;
        this._label = null;
        this._shown = null;
        this._expanded = null;
        this._loading = false;
    }
}
