# A restaurant's own till: brand packs

Every restaurant that buys Alpha POS wants the till to be **theirs**: their
name on the screen, their logo, their colours, their money and their language.
None of this needs a programmer any more: the till reads it from a **brand
pack**, one folder with a short text file and a few pictures.

- The **control center's Brand Studio** makes packs for you: upload a logo,
  pick colours, look at the preview, download the restaurant's installer.
- This page shows how to make or fix a pack **by hand** and how to check it
  before a restaurant sees it. You need only Notepad and the logo.

![Demo Kafe on the sign-in screen](shots/brand-packs/demo-kafe/login.jpg)

*The example pack «Demo Kafe» (a made-up café in Tashkent), on the sign-in screen.*

## 1. What is in a pack

A pack is a folder. Only two files are required; the till makes do without the
others.

| File | Needed? | What it is | Size |
|---|---|---|---|
| `brand.json` | **yes** | The restaurant's name, colours, country, money, receipt texts. A text file. | — |
| `mark.png` | **yes** | The logo's square sign (the "mark"), on a **transparent** background. Shown on the top bar, the sign-in screen, the splash, the customer display, the window. | square, at least **512 × 512** px |
| `wordmark.png` | no | The logo written out, wide, for **light** backgrounds (sign-in, customer display, About). | wide, e.g. 1400 × 480 px |
| `wordmark-dark.png` | no | The same for **dark** backgrounds (night look, the hall board). Usually white letters. | same as above |
| `receipt.png` | no | The logo for the paper receipt: **black and white only**, exactly **576 px wide**, at most 400 px high. | 576 × ≤ 400 px |
| `app.ico` | no | The icon of the desktop shortcut (the installer makes one from the mark if it is missing). | 16 to 256 px |
| `splash.png` | no | A full-screen picture shown for two seconds when the till starts. | 1920 × 1080 px (16:9) |

Without `wordmark.png` the till shows the mark and the name in big letters.
Without `receipt.png` it prints the mark and the name. Without `splash.png` the
start-up shows the mark on the restaurant's main colour. Without `mark.png`
(or with a broken one) it shows the first letter of the name on the main
colour. **Nothing ever stays blank, and a mistake never stops the till.**

A finished example is in the code: `assets/brand-packs/examples/demo-kafe/`.

## 2. Make one, step by step

### Step 1: start from the example

Copy the folder `assets/brand-packs/examples/demo-kafe` and rename the copy
after the restaurant, for example `navruz-kafe`.

### Step 2: the pictures

1. **mark.png** — the restaurant's sign, square, background transparent (a
   PNG with "transparency" or "alpha"). If the logo is a wide one, cut the
   symbol out of it (or put the whole logo on a square transparent canvas).
   Make it at least 512 × 512 pixels; 1024 × 1024 is better. A round badge or
   a coloured square tile works too.
2. **wordmark.png / wordmark-dark.png** (optional) — the logo with the name,
   wide. One for light backgrounds (dark letters), one for dark backgrounds
   (light letters).
3. **receipt.png** (optional) — thermal printers print only black dots, so this
   picture must be black and white, 576 pixels wide. If you skip it, the till
   makes one from the mark and the name.

Delete the example's pictures you do not replace (an old Demo Kafe picture
would otherwise show up).

### Step 3: the text file `brand.json`

Open `brand.json` in Notepad and change the values between the quotes. The
example says:

```json
{
  "schema": 1,
  "id": "demo-kafe",
  "version": 1,
  "name": "Demo Kafe",
  "tagline": "Har kuni yangi non",
  "powered_by": true,
  "colors": {
    "primary": "#1F6F78",
    "on_primary": "#FFFFFF",
    "accent": "#E8A33D",
    "paper": "#F8F5EF"
  },
  "look": "light",
  "region": {
    "country": "UZ",
    "time_zone": "Asia/Tashkent",
    "utc_offset_minutes": 300,
    "currency": { "code": "UZS", "symbol": "so'm", "decimals": 0, "symbol_after": true },
    "language": "uz",
    "keyboard": "uz",
    "map_center": [41.2856, 69.2034]
  },
  "payments": { "mode": "server", "methods": [] },
  "receipt": {
    "title": "DEMO KAFE",
    "thanks": "XARIDINGIZ UCHUN RAHMAT!",
    "footer": "Toshkent, Chilonzor · demo manzil"
  },
  "features": { "smart_coin": false, "ready_voice": false },
  "updates": { "manifest_url": "" },
  "installer": { "product_name": "Demo Kafe POS", "shortcut_name": "Demo Kafe" }
}
```

What each line means:

| Line | In plain words |
|---|---|
| `schema` | Always `1`. |
| `id` | A short code for the restaurant, never changed afterwards: small Latin letters, digits and `-` (`navruz-kafe`). |
| `version` | Start with `1`; add one every time you change the pack. Tills use it to notice a new version. |
| `name` | The restaurant's name as people write it (at most 40 letters). It goes on the top bar, the sign-in screen, the customer display and the window. |
| `tagline` | A short line under the name on the sign-in screen and the splash. Leave `""` for none. |
| `powered_by` | `true` shows a small "by Alpha POS" under the logo; `false` hides it. |
| `colors.primary` | The main colour: buttons, prices, what is selected, the splash, the hall board. Choose a **strong, rather dark** colour from the logo. |
| `colors.on_primary` | The colour of text on the main colour, usually `#FFFFFF` (white). If it is hard to read, the till picks black or white by itself. |
| `colors.accent` | A second colour from the logo for highlights (gold, orange…). Same as `primary` if the logo has one colour. |
| `colors.paper` | The background: a very light, warm white (`#F8F5EF`). Must be light. |
| `look` | How a **new** till starts: `light` (recommended), `dark`, or `auto` (light by day, dark at night). Staff can change it in Settings; a till that already has a look keeps it. |
| `region.country` | Two letters: `UZ` (Uzbekistan) or `TR` (Turkey) are fully set up (money, phones, clock). Any other country works too, with the lines below filled in. |
| `region.time_zone`, `utc_offset_minutes` | The restaurant's clock: Tashkent is `300` (UTC+5), Istanbul `180` (UTC+3). The till keeps this offset all year. |
| `region.currency` | The money: `code` (`UZS`, `TRY`, `KZT`, `USD`…), the `symbol` shown next to prices (`so'm`, `TL`, `₸`, `$`), `decimals` (`0` for so'm, `2` for lira, dollars, euros) and whether the symbol comes after the amount (`true`: "7,50 TL") or before (`false`: "$7,50"). |
| `region.language` | The language of a new till: `uz`, `ru`, `en` or `tr`. |
| `region.keyboard` | The on-screen keyboard of a new till: `uz`, `ru`, `uz-cyrl`, `en` or `tr`. |
| `region.map_center` | Where the delivery map opens: `[latitude, longitude]` of the restaurant (from Google Maps: right-click on the place). |
| `payments.mode` | `server`: the payment methods set up on the restaurant's server (usual). `fixed`: only the methods listed, for example `[{"code": "CASH", "label": "Nakit"}, {"code": "CARD", "label": "Kart"}]`. Codes: `CASH`, `CARD`, `HUMO`, `UZCARD`, `PAYME`, `CLICK`. |
| `receipt.title`, `thanks`, `footer` | The receipt's texts on a new till (the title prints only when there is no receipt logo). Managers can change them later in Settings → Receipt; their changes stay. |
| `features.smart_coin` | `true` only for restaurants with the Smart Coin loyalty programme. |
| `features.ready_voice` | `true`: the hall board says "your order is ready" out loud. |
| `updates.manifest_url` | The restaurant's update channel (starts with `https://`). Leave `""` if you install new versions by hand. |
| `installer` | The names of the desktop shortcut and of the app in Windows' list of programs. |

Keep the quotes, commas and brackets exactly as they are. Save the file as
**UTF-8** (Notepad: *Save as → Encoding: UTF-8*) so letters such as ş, ğ, oʻ
stay right.

**Another country, for example Kazakhstan:**

```json
  "region": {
    "country": "KZ",
    "time_zone": "Asia/Almaty",
    "utc_offset_minutes": 300,
    "currency": { "code": "KZT", "symbol": "₸", "decimals": 0, "symbol_after": true },
    "language": "ru",
    "keyboard": "ru",
    "map_center": [43.2389, 76.8897]
  }
```

Phone numbers there are taken as the cashier types them, best with the country
code (`+7 701 …`).

### Choosing colours

- The till is **light**: white cards on the `paper` background, the `primary`
  colour only on buttons, prices and what is selected. Full-colour screens are
  only the start-up splash and the hall board for the customers.
- Pick `primary` from the logo: its strongest colour. Very light colours
  (yellow, light grey) still work, the till darkens the text on them.
- The till makes the **night look** and the kitchen screen from the same
  colours by itself, and checks that every text is readable (at least 4.5:1).

### Step 4: check it before anyone else sees it

**On any PC, without installing anything:** with the till program
(`alpha-pos.exe`, or `alpha-pos` on Linux), run in a command window:

```
alpha-pos.exe --snapshot preview --brand-pack C:\packs\navruz-kafe
```

It draws the till's screens with the pack into the folder `preview`: the
sign-in (`login-…`), the order screen (`order-day-…`), payment (`pay-…`), the
customer display (`display-…`), the hall board (`board-…`), the licence screen
(`licence-…`), Settings → About (`settings-about-…`), the start-up splash
(`splash-…`) and a receipt (`receipt-576.png`). It also writes
**`brand-pack-report.txt`**: which pack it read and every problem it found.
"No problems found." is what you want to see.

**On a till:** close the till, put the pack's files in the folder

```
%APPDATA%\AlphaPOS-Kassa\brand\
```

(type that into the Explorer address bar), and start the till again. Settings
→ About now shows **Brand pack: navruz-kafe v1**. The till writes any problem
in its log (Settings → Status shows where the log is).

### Step 5: one file to send

Select the files inside the pack folder, *Send to → Compressed (zipped)
folder*, and rename the ZIP to `navruz-kafe.alphabrand`. The till, the
installer and the control center read it like the folder (at most 8 MB).

## 3. Changing a pack later

Change what you need and raise `version` by one. On the tills, a new version
replaces only what nobody changed by hand: if a manager wrote their own
receipt footer or chose the night look, that stays.

A till that moves to another restaurant (another `id`) takes the new
restaurant's receipt texts, update channel, look and language — again, only
where nobody changed them.

## 4. What the till shows

| | |
|---|---|
| ![Order screen](shots/brand-packs/demo-kafe/order.jpg) | ![Payment](shots/brand-packs/demo-kafe/pay.jpg) |
| The top bar: the mark and the name, the main colour on the Pay button and the prices. | Payment. |
| ![Customer display](shots/brand-packs/demo-kafe/display-welcome.jpg) | ![Customer display with an order](shots/brand-packs/demo-kafe/display-order.jpg) |
| The customer display while nobody orders… | …and while an order is built. |
| ![Hall board](shots/brand-packs/demo-kafe/board.jpg) | ![A ready number](shots/brand-packs/demo-kafe/board-ready.jpg) |
| The hall board in the main colour, with the dark wordmark. | A number that just became ready. |
| ![Night look](shots/brand-packs/demo-kafe/order-night.jpg) | ![About](shots/brand-packs/demo-kafe/about.jpg) |
| The night look, made from the same colours. | Settings → About names the pack. |
| ![Licence screen](shots/brand-packs/demo-kafe/licence.jpg) | ![Start-up splash](shots/brand-packs/demo-kafe/splash.jpg) |
| The licence screen. | The start-up splash: the mark on the main colour. |

The receipt: ![Receipt](shots/brand-packs/demo-kafe/receipt.png)

## 5. When something is wrong

The report (or the till's log) has one line per problem, saying what the till
did instead. The usual ones:

| The line says | What to do |
|---|---|
| `mark.png is missing: the name's first letter shows instead` | Add the logo's sign as `mark.png`. |
| `mark.png is 300x200 px, not square` | Put the sign on a square transparent canvas. |
| `mark.png is 256x256 px (at least 512 x 512 is needed)` | Export the logo bigger. |
| `wordmark.png: not a PNG the till can read` | Save the picture as PNG again (not JPG renamed to .png). |
| `"colors.primary" must be a colour like #8B1E2D` | Write the colour as `#` and six digits/letters. |
| `"colors.on_primary" … reads at only 2.1:1` | Nothing: the till picked a readable text colour. |
| `"colors.paper" … is too dark for a light background` | Choose a very light colour. |
| `receipt.png is 600 px wide (576 expected)` | Make it exactly 576 px wide (it still prints, scaled). |
| `receipt.png is not 1-bit black and white` | Save it as black and white only (it still prints). |
| `brand.json is not valid JSON` | A quote, comma or bracket is missing: compare with the example. The till uses its built-in brand until it is fixed. |
| `schema 2 is newer than this till reads` | The pack was made for a newer till: update the till. |

## 6. The built-in brands (for the team)

The three restaurants the till was first made for (Smart Food, Şehir Cafe,
Sultan Tandir) still have their own builds (`ALPHA_POS_BRAND_KIT`, README),
which look exactly as before. `tools/kit-to-pack.py` turns each of them into a
pack from their own pictures in `assets/brand/`, so any build can be dressed
as them:

```
python3 tools/kit-to-pack.py          # dist/brand-packs/smart-food/, shehir-cafe/, sultan-tandir/ (+ .alphabrand)
```

How close a pack comes to the hand-made kit (left: the kit's own build, right:
the universal build with the exported pack) is in
[`shots/brand-packs/kit-vs-pack/`](shots/brand-packs/kit-vs-pack/). The packs
use the till's generic brand screens, which are lighter than Şehir Cafe's
green sign-in panel and splash; everything else (logo, name, colours, money,
language, payments, receipt) is the same.

To check that a change to the till moves no pixel of a built-in brand (it
builds the kit from `main` and from the working tree, draws both at the same
moment and compares every picture):

```
tools/kit-regression.sh sultan            # or smartfood, shehir; a commit as 2nd argument
```

or by hand, with two builds:

```
alpha-pos --snapshot before/        # with the old build
alpha-pos --snapshot after/         # with the new build
python3 tools/snapshot-diff.py before/ after/ --diffs diffs/
```
