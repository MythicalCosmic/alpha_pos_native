# Claude memory for the Alpha POS Tree workspace (exported 2026-11-25)

These are Claude Code's memory notes from the Windows laptop. They cover
2026-11-15 to 2026-11-25: the operator role, the Rust till 0.1.x, desktop
1.0.4x/1.0.50, Smart Coin, prod access recipes and the owner's working style.

## Restore on Linux

1. Put the workspace at the same kind of path as before, for example
   `/home/cosmic/Projects/Alpha POS Tree`.
2. Claude Code keeps memory per project folder. The folder name is the
   project's absolute path with `/` and spaces replaced by `-`, under
   `~/.claude/projects/`:

       mkdir -p ~/.claude/projects/-home-cosmic-Projects-Alpha-POS-Tree/memory
       unzip claude-memory-20261125.zip -d ~/.claude/projects/-home-cosmic-Projects-Alpha-POS-Tree/memory

   (`MEMORY.md` is the index Claude reads first.) If the path differs, open
   Claude Code in the workspace once and use the folder it creates.
3. The notes give Windows paths (`C:\Users\mythi\...`). On Linux they map to
   your home folder: the repos under `Projects/Alpha POS Tree/`, keys under
   `Documents/Projects/.keys/`, and the old Linux notes under
   `Documents/claude-memory/`.

## Where things stood on 2026-11-25

**Rust till** (`alpha_pos_native`, branch `feature/operator-role`, at e211cc2).
Version 0.1.7 has:
- full phone numbers, a ✎ note on every dish, and the kitchen running clock
  with note boxes;
- delivery details typed (the map is optional) and operators can cancel;
- the old-style queue screen, and the old receipt with the Smart Food
  logo;
- caller names in the top bar, Uzbek errors, pay later, and order tabs.

The update server (`pos.smartfood.work/alpha-pos/updates`) still offers
0.1.4. Versions 0.1.5 to 0.1.7 are not published. The owner installs from
the setup file.

**Desktop backend** (`alpha_pos_local`, branch `feature/operator-role`, at
26f674a). Version 1.0.50 is installed at the restaurant. It has:
- CHEF kitchen permissions;
- the panel port moved to 8780, which frees 8765 and 8766 for the operator
  phones.

**Cloud** (`alpha_pos_server` `feature/telegram-confirmation` 34b8ebe) is live
on VPS8. The switch `SMARTFOOD_ORDERS_NEED_CONFIRMATION` is OFF.

**Still open:**
- The old till's back-office screens: categories, products, users and roles,
  courier QR, backup. The old till's code is at github.com/otabek-2702/smart-pos
  and the operator app at github.com/otabek-2702/alpha-pos-operator; read them
  only, do not run them.
- Publish till 0.1.7 to the update server.
- The owner should confirm the receipt feedback phone +998 90 205 50 80.
- The operator account, then turning the confirmation switch on.
- The licence and TUF control server (78.111.91.113) was down. Tills lock 7
  days after their last contact with it.

## Building on Linux

- **Till installer:** `alpha_pos_native/tools/build-installer.sh`
  cross-compiles the Windows setup. It needs the isolated toolchain; see
  `alpha-pos-native-fit-20261121.md`.
- **Desktop installer** (`build_installer.ps1`: PyInstaller, then Inno Setup):
  needs Windows. The old route was a Wine build box. Building from Linux
  needs that again or a Windows machine.
