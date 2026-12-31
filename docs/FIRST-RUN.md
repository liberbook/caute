# Your first run: checklist

For new users: the first time you start Caute on your own chats, that is, on the data of the
official SimpleX desktop app in `~/.local/share/simplex`. It takes a few minutes and makes
sure nothing can be lost. Background is in the
[manual](MANUAL.md#using-the-same-data-as-the-official-app), section "Using the same data as
the official app".

The commands below use the installed programs, `caute` and `caute-tui`. With an AppImage,
write `./Caute-*.AppImage` for `caute` and `./Caute-*.AppImage --tui` for `caute-tui`; after
building from source they are in `target/release/`.

## 1. Before

- [ ] Install Caute (see "Download" in the [README](../README.md)).
- [ ] Check the core version: the official app's "About" shows it. This client was developed
      against core 7.1.6. The core's number is not the app's (app 7.1.7 contains core 7.1.6).
      Another series than 7.1 may work, but has not been tested; the client says so at start.
- [ ] Know your database passphrase, unless the official app stores it (Settings → Database
      passphrase → "Save passphrase"). If it is stored, this client reads it and does not ask.
- [ ] **Quit the official app completely**: use Quit in its tray icon or menu, not only the
      window's close button. Then check that it is gone:

      ```
      pgrep -af simplex
      ```

      Nothing from `/opt/simplex` should be listed.
- [ ] **Back up the two databases** (and any `-wal`/`-shm` files next to them):

      ```
      mkdir -p ~/simplex-backup
      cp -p ~/.local/share/simplex/simplex_v1_chat.db ~/.local/share/simplex/simplex_v1_agent.db ~/simplex-backup/
      ls ~/.local/share/simplex/simplex_v1_*.db-* 2>/dev/null && cp -p ~/.local/share/simplex/simplex_v1_*.db-* ~/simplex-backup/
      ```

      Received files (`simplex_v1_files/`) are not changed by opening the database and are
      not part of this copy.

## 2. Run

- [ ] Start the terminal client first. Its messages are easiest to read there:

      ```
      caute-tui
      ```

- [ ] If it says the official app is running, the app is not fully closed (step 1).
- [ ] If it asks for the passphrase, type it.
- [ ] **If it asks to upgrade the database, say no (`n`)** unless you mean to upgrade. After
      an upgrade, the official app with an older core cannot open the database. With the
      default `--core-lib`, the core is the official app's own, so no upgrade should be
      needed.
- [ ] If it stops with an error, the text says why. The core's own output is in
      `~/.local/state/caute/core.log`.

## 3. What to check

- [ ] The chat list shows your chats, unread counts and the right profile (`Ctrl+P` lists
      the profiles).
- [ ] The status line shows the servers connected. If you use a SOCKS proxy (Tor, for
      example), check in Settings (`F2`) → Network that it is on. It is read from the
      official app's settings.
- [ ] Open a chat: it opens at the first unread message, and older messages load as you go up.
- [ ] Send a message to your own notes (or to a contact who expects it). Check that it is
      delivered.
- [ ] Receive a message, and open a received file (`o`).
- [ ] Quit with `Ctrl+Q`. Wait until the program has ended. Closing the database can take a
      moment.
- [ ] Optional: start the window client, `caute`, and repeat a few of
      these checks.
- [ ] Optional: while this client runs, start the official app. It should close by itself,
      and this client shows a notification that the data is in use.

## 4. Going back to the official app

- [ ] Quit this client (`Ctrl+Q`, or Quit in the tray menu of the window client). Closing
      the window does not quit it if "Keep running in tray when closed" is on.
- [ ] Start the official app. Messages sent and received in this client are there.
- [ ] Settings you changed in this client (network, privacy) were saved in
      `~/.config/caute/preferences.properties` only. The official app keeps its own.

## 5. If something went wrong

Quit both programs. Then put the backup back:

```
cp -p ~/simplex-backup/simplex_v1_chat.db ~/simplex-backup/simplex_v1_agent.db ~/.local/share/simplex/
rm -f ~/.local/share/simplex/simplex_v1_chat.db-wal ~/.local/share/simplex/simplex_v1_chat.db-shm \
      ~/.local/share/simplex/simplex_v1_agent.db-wal ~/.local/share/simplex/simplex_v1_agent.db-shm
```

(If you backed up `-wal`/`-shm` files in step 1, copy those back instead of removing them.)

**Warning about restoring.** SimpleX keeps encryption state (ratchets, queues) in the
database. Messages sent or received after the backup are missing from the restored copy.
Restoring an older database after you have exchanged messages can break those connections,
and contacts may need to reconnect. Restore only if the database is really damaged or was
upgraded by mistake. Send a report with `core.log` and what you saw.
