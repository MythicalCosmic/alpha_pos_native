# Pilot checklist: Alpha POS on a real till

Alpha POS and Smart POS talk to the same till server, so they can run on
the same PC and you can switch between them at any time. Nothing has to be
migrated:
- orders and shifts belong to the till server, not to the app;
- staff and PINs are the same.

## 1. Install

1. Copy `AlphaPOS-Setup-0.1.0.exe` to the till PC and run it. No admin
   rights are needed.
   - Windows SmartScreen may warn, because the file is not signed yet: choose
     **More info → Run anyway**.
   - To install without questions (many PCs): `AlphaPOS-Setup-0.1.0.exe /S`.
2. Start **Alpha POS** from the desktop.
   - On the main PC, which runs the Alpha POS server, it connects by itself.
   - On a second PC, type the main PC's address on the first screen, for
     example `192.168.1.20`.
3. Sign in with a cashier's PIN, as in Smart POS.

## 2. Printer

**Settings → Printers → Add a printer.**

1. **Connection:**
   - Pick the printer under *Found on this computer* (the Windows printers
     appear there).
   - Or type a network printer's IP address.
   - The *Virtual printer* saves receipts as pictures, for trying things out.
2. **Model:** pick the model, or *Generic 80 mm* / *Generic 58 mm*. Press
   **Print a test page**:
   - The ruler on the page shows whether the whole width prints. If the right
     side is cut off, choose a narrower model.
   - If nothing prints at all, go back and switch on **Print through the
     Windows driver**. This works with any printer that has a driver.
3. **Jobs:** customer receipts, kitchen tickets (and which categories),
   copies, and whether the cash drawer is plugged into this printer.
4. Under **When things print**, choose:
   - the receipt after payment: always, with a button, or never;
   - kitchen tickets;
   - Telegram orders;
   - the drawer for cash.

**Settings → Receipt:**
- name, address and phone, the thank-you line, the QR (for example the
  Telegram bot's link);
- the preview shows exactly what prints;
- for a logo, put a black-and-white `logo.png` in the folder shown there
  (`%APPDATA%\AlphaPOS-Kassa`).

## 3. Scanner and Smart Coin

- **Till server 1.0.47 (Smart Food today) has no Smart Coin at the till.**
  The app sees this and hides the Smart Coin box; nothing else changes. It
  comes back by itself once the till server is updated.
- With a till server that has it: the USB QR scanner works on any screen.
  Scan a member's QR in the Telegram app and their card appears on the
  ticket. Without a scanner, tap the Smart Coin box and type the phone
  number, or the 11 digits under the QR.

## 4. Operator phones

1. Tap the phone icon at the top, then switch on **Operator phones**.
2. Windows asks whether Alpha POS may use the network. Choose **Private
   networks** and **Allow**. Without this, phones cannot connect.
3. Phones already paired with Smart POS on this PC reconnect by themselves:
   the pairing file is the same. A new phone scans **Connect a phone (QR)**
   once.
4. Test: press *Sinov yuborish* in the phone app. A caller should pop up on
   the till.

## 5. Other screens (optional)

- **Customer display:** connect a second monitor, then in **Settings →
  Screens → Second monitor** choose *Customer sees the ticket* (counter) or
  *Order numbers board* (hall TV).
- **Kitchen screen:** install on the kitchen PC and choose **Settings →
  Screens → This computer: Kitchen screen**. It starts on the dark look
  (high contrast); **Settings → Appearance** can change it like on a till.
  - Sign in with the account the kitchen uses today (the cashier account
    "Povr Smart"): cashiers are listed after chefs and managers. Signing in
    asks to open a shift, as it does today.
  - Chef accounts work only after the till server update (branch
    `fix/chef-kitchen-access`, not released yet).
  - More orders than fit: swipe left or right, or the ‹ › buttons at the top.
    On a keyboard or bump bar, 1–9 marks that ticket ready and the arrows
    turn the page. The strip at the bottom adds up the dishes still to cook.

## 6. Owner reports in Telegram

Do this on the main PC only. The bot must run on one computer: **if Smart
POS already runs the reports bot with the same token, switch it off there
first**, or both apps answer and fight over the bot.

1. In Telegram, create a bot with **@BotFather** and copy its token.
2. **Settings → Reports:** paste the token and press **Connect**.
3. Press **Link the owner**. The owner scans the QR with their phone, or
   opens the link. It works once, for 10 minutes.
4. The morning report goes out at 03:10 by default. The owner can also ask
   any time: /today, /week, /cashiers, /orders, /export.

## 7. Weak or old PCs

- **Settings → Appearance → Animations: Off** makes everything lighter.
- If the window stays black or empty, switch on **Draw without the graphics
  card**. The app also switches to it by itself when the graphics driver
  fails.

## 8. Shifts

- Signing in asks **"Open a new shift?"** for a cashier who has none. A
  shift left open from an earlier day is shown at sign-in, with
  **Close it now**.
- **Close shift** (top bar, or the name menu): unpaid orders are checked
  first, then the blind count (cash required, cards and Payme optional), a
  recount if the cash does not match, a note for a difference, and the
  cashier's own PIN. The **Z report** prints by itself (switch: Settings →
  Printers → When things print).
- **X report** any time from the name menu or the Shift screen.

## 9. Updates

The app checks `https://pos.smartfood.work/alpha-pos/updates/manifest.json`
20 seconds after it starts and every 6 hours. When there is a newer version
an **Update** pill shows in the top bar; a manager taps it, the installer is
downloaded, checked (SHA-256) and run, and the app starts again.

## 10. Going back

Close Alpha POS and open Smart POS: everything is still there. To remove
Alpha POS, use Windows *Apps*, or run `uninstall.exe --uninstall` in its
folder. The settings are kept.

## What to check on the first day

- **Sounds:** they have never been heard on a real till. Send a test
  Telegram order (chime) and a kitchen order (beep). **Settings → Sounds**
  has a switch for each sound, a Test button and Low / Medium / High.

- **Payments:** card, cash with change, split. The receipt prints and the
  drawer opens for cash.
- **Kitchen tickets:** one per sent order, with the right categories.
- **Telegram orders:** they print by themselves.
- **Scanner:** reads members' QR codes and gift codes.
- **Shift close:** the steps above, then the Z report printed and signed.
- **Operator phones:** callers pop up with their card and open orders.
- **Owner reports:** the owner gets /today in Telegram.
