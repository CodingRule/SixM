---
name: SixM
description: The night palette of a ship's chart display, for a server launcher and its public server list.
colors:
  water: "#070b10"
  water-raised: "#0c121a"
  water-rule: "#1a2531"
  land: "#14140e"
  land-raised: "#1c1b13"
  land-rule: "#2c2b1f"
  ink: "#dcdfd2"
  ink-soft: "#a3a696"
  ink-faint: "#878a7b"
  depth-1: "#a4d3e8"
  depth-2: "#74b4d3"
  depth-3: "#4c91b7"
  depth-4: "#2f6d95"
  depth-5: "#1f4e72"
  depth-6: "#163852"
  magenta: "#e0218a"
  magenta-wash: "#2a0d1f"
  magenta-ink: "#ff8cc9"
  on-magenta: "#14030c"
  coral: "#ff6a5e"
  orange: "#ff9a1f"
  error-ink: "#ffb0a8"
typography:
  display:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, -apple-system, Helvetica Neue, sans-serif"
    fontSize: "2rem"
    fontWeight: 650
    lineHeight: 1.15
    letterSpacing: "-0.01em"
  headline:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, -apple-system, Helvetica Neue, sans-serif"
    fontSize: "17px"
    fontWeight: 600
    lineHeight: 1.25
  title:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, -apple-system, Helvetica Neue, sans-serif"
    fontSize: "15px"
    fontWeight: 600
    lineHeight: 1.45
    letterSpacing: "0em"
  body:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, -apple-system, Helvetica Neue, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.45
    fontFeature: "tnum"
  body-small:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, -apple-system, Helvetica Neue, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.45
    fontFeature: "tnum"
  label:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, -apple-system, Helvetica Neue, sans-serif"
    fontSize: "11px"
    fontWeight: 500
    lineHeight: 1
    letterSpacing: "0.04em"
  sounding:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, -apple-system, Helvetica Neue, sans-serif"
    fontSize: "13px"
    fontWeight: 600
    lineHeight: 1
    fontFeature: "tnum"
  mono:
    fontFamily: "Cascadia Mono, Cascadia Code, Consolas, SF Mono, Menlo, monospace"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.5
  mono-small:
    fontFamily: "Cascadia Mono, Cascadia Code, Consolas, SF Mono, Menlo, monospace"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.5
rounded:
  none: "0"
  ease: "2px"
spacing:
  tight: "6px"
  cell: "8px"
  gap: "10px"
  gutter: "16px"
  panel: "18px"
  section: "26px"
  rail: "68px"
  detail: "320px"
  status: "28px"
  toolbar: "52px"
  row: "48px"
  control: "32px"
components:
  button:
    backgroundColor: "{colors.land-raised}"
    textColor: "{colors.ink}"
    rounded: "{rounded.ease}"
    padding: "0 12px"
    height: "32px"
  button-disabled:
    backgroundColor: "{colors.land-raised}"
    textColor: "{colors.ink-faint}"
  button-primary:
    backgroundColor: "{colors.magenta}"
    textColor: "{colors.on-magenta}"
    rounded: "{rounded.ease}"
    padding: "0 12px"
    height: "32px"
  button-primary-wide:
    backgroundColor: "{colors.magenta}"
    textColor: "{colors.on-magenta}"
    rounded: "{rounded.ease}"
    height: "38px"
    width: "100%"
  button-danger:
    backgroundColor: "transparent"
    textColor: "{colors.coral}"
    rounded: "{rounded.ease}"
    padding: "0 12px"
    height: "32px"
  rail-button:
    backgroundColor: "transparent"
    textColor: "{colors.ink-faint}"
    rounded: "{rounded.ease}"
    padding: "7px 0 6px"
  rail-button-hover:
    backgroundColor: "{colors.land-raised}"
    textColor: "{colors.ink}"
  rail-button-current:
    backgroundColor: "{colors.magenta-wash}"
    textColor: "{colors.ink}"
  rail-button-pressed:
    backgroundColor: "{colors.land-raised}"
    textColor: "{colors.ink}"
  search-field:
    backgroundColor: "{colors.water-raised}"
    textColor: "{colors.ink}"
    rounded: "{rounded.ease}"
    padding: "0 8px"
    height: "32px"
  text-field:
    backgroundColor: "{colors.water}"
    textColor: "{colors.ink}"
    typography: "{typography.mono}"
    rounded: "{rounded.ease}"
    padding: "0 9px"
    height: "34px"
  table-row:
    backgroundColor: "{colors.water}"
    textColor: "{colors.ink}"
    height: "48px"
    padding: "0 8px"
  table-row-hover:
    backgroundColor: "{colors.water-raised}"
  table-row-selected:
    backgroundColor: "{colors.magenta-wash}"
  sounding-shallow:
    backgroundColor: "{colors.depth-1}"
    textColor: "#06131b"
    typography: "{typography.sounding}"
    rounded: "{rounded.ease}"
    padding: "0 6px"
    height: "24px"
  sounding-deep:
    backgroundColor: "{colors.depth-6}"
    textColor: "#d6e2e8"
    typography: "{typography.sounding}"
    rounded: "{rounded.ease}"
    padding: "0 6px"
    height: "24px"
  chip:
    backgroundColor: "transparent"
    textColor: "{colors.ink-soft}"
    typography: "{typography.mono-small}"
    rounded: "{rounded.ease}"
    padding: "2px 7px"
  kbd:
    backgroundColor: "{colors.land}"
    textColor: "{colors.ink-soft}"
    rounded: "{rounded.ease}"
    padding: "2px 5px"
---

# Design System: SixM

## Overview

**Creative North Star: "Night Chart"**

SixM is drawn in the night palette of a ship's chart display. The ground is near-black water with a blue cast; the chrome around it (rail, detail panel, status bar) is dark land khaki. Text is a pale, slightly green-grey ink. A fixed six-step ramp of depth blues is the only blue scale, and it carries one meaning: shallow is close, deep is far. Chart magenta, the first stop of the logo's own gradient, is the overprint: it marks what is selected, what has focus, and the one primary action. Coral and orange are lights, lit only for live states and faults.

The system is dense and flat. It is built for a 940px-minimum desktop window that is operated, not read: 13px text, 48px rows, 32px controls, hairline rules instead of cards, square corners eased by 2px. Typefaces are the system's own by the owner's decision; no web font is loaded. Character comes from how type is set: upright for names and for the product's own words, italic for what a server reports about itself right now, tabular figures everywhere. The same world is used more lightly on the public server-list page, at a reading scale.

**Key Characteristics:**
- Two grounds, water and land, each with its own raised step and its own rule colour.
- One blue ramp with one meaning; no other blues.
- Magenta as overprint on dark, never as a wash across a surface.
- Italic for live reported values, upright for everything else.
- Hairline rules, 2px corners, one shadow in the whole system.
- System fonts only, tabular figures throughout.

## Colors

A near-black chart at night: blue-cast water, khaki land, pale ink, one ramp of depth blues, and three colours taken from the logo.

### Primary
- **Chart Magenta** (`magenta`): the overprint. Fills the primary button, the checked checkbox and the connected lamp; outlines the selected table row and the current rail item; rules the top edge of the open console; colours text selection.
- **Magenta Ink** (`magenta-ink`): magenta at text weight on dark. The focus ring, links, the console prompt mark, the caret, and the focused border of fields.
- **Magenta Wash** (`magenta-wash`): the ground under a selection (selected row, current rail item). Always paired with a 1px Chart Magenta edge.
- **On Magenta** (`on-magenta`): the near-black ink set on a Chart Magenta fill (primary button label, check mark, selected text).

### Secondary
- **Depth 1 to Depth 6** (`depth-1` … `depth-6`): the sounding ramp, pale to deep. As a background tint it encodes ping: under 30, 60, 100, 150, 250 ms, and 250 or more. Each tint carries its own contrasting ink (near-black on steps 1 to 3, near-white on steps 4 to 6). As a text colour, Depth 1 marks machine text (inline code, script output in the console, the saved confirmation, the TLS mark on the site); Depth 2 colours the lock icon of a secured server.

### Tertiary
- **Light Coral** (`coral`): faults and stops. Error lines in the console, a full server's scale bar and flag, the outline and label of the Disconnect button.
- **Light Orange** (`orange`): in-progress and caution. The pulsing lamp while connecting, warning lines in the console.
- **Error Ink** (`error-ink`): coral lightened for running text. Error lists, field errors, the warning under the Connect action.

### Neutral
- **Water** (`water`): the ground of the window and of every content area: the table, the settings page, the site. Also the inside of text fields and unchecked boxes.
- **Water Raised** (`water-raised`): one step up on water. Row hover, the search field, the console prompt bar, skeleton bars, code blocks on the site.
- **Water Rule** (`water-rule`): every hairline drawn on water. Row dividers, the toolbar's lower edge, the list foot, section dividers.
- **Land** (`land`): chrome. The rail, the detail panel, the status bar, keycaps, list items in settings, the site's note.
- **Land Raised** (`land-raised`): one step up on land. Default buttons, rail hover, the pressed Console rail item.
- **Land Rule** (`land-rule`): every hairline drawn on land, default button and chip borders, scrollbar thumbs.
- **Ink** (`ink`): primary text and the fill of a scale bar.
- **Ink Soft** (`ink-soft`): secondary text. Tags, hints, descriptions, the status line.
- **Ink Faint** (`ink-faint`): tertiary text and quiet marks. Column labels, addresses, placeholders, idle icons, the scale bar's rule, the hover border of buttons.

### Named Rules
**The Only Blues Rule.** The depth ramp is the only blue scale. No blue is introduced outside it; a new blue need is met by a step of the ramp. The water neutrals are near-black with a blue cast, not blues.

**The Overprint Rule.** Chart Magenta appears as an edge, a small fill, or text, never as a surface. Its fills are the primary action, a checked box and the connected lamp; everything else magenta is a 1px line or Magenta Ink.

**The Lights Rule.** Coral and orange are lit only by state: connecting, warning, error, full, disconnect. They are never decoration and never navigation.

**The Matching Rule.** A hairline takes the rule colour of the ground it is drawn on: Water Rule on water, Land Rule on land.

## Typography

**Display Font:** Segoe UI Variable Text (with Segoe UI, system-ui, -apple-system, Helvetica Neue, sans-serif)
**Body Font:** the same stack
**Label/Mono Font:** Cascadia Mono (with Cascadia Code, Consolas, SF Mono, Menlo, monospace)

**Character:** One system sans doing all the talking, with a system mono for anything a machine wrote or a person types to one. System fonts only is the owner's decision. The voice comes from posture, not from the face: upright against italic, and figures that hold their columns.

### Hierarchy
- **Display** (650, 2rem, 1.15, -0.01em): the server-list site's page heading only. The launcher has no display size.
- **Headline** (600, 17px, 1.25, balanced): the selected server's name in the detail panel; the empty state's heading. On the site, section headings sit at 1.25rem, 650.
- **Title** (600, 15px): the toolbar's view name; italic at the same size and weight for the figures in the facts strip.
- **Body** (400, 13px, 1.45): everything in the launcher. Names and field labels are 600. Running text keeps a measure of 62 to 66ch. The site's body is 16px at 1.6, measure 68ch.
- **Small** (400, 12px): tag lines, the status bar, the list foot, hints under actions.
- **Label** (500, 11px, 0.04em, uppercase): column headers, the facts strip's terms, block headings in the detail panel, the console's title. Rail labels are 11px without uppercase or tracking.
- **Sounding** (italic 600, 13px, line-height 1): the ping figure on its depth tint; 11px in the depth key.
- **Mono** (400, 13px, 1.5): the console log and prompt, address fields. 12px for addresses in rows, resource chips and inline code; 11px for keycaps.

### Named Rules
**The Soundings Rule.** Italic is for what a server reports about itself right now: tags, player counts, ping, who is on, its variables. Names of things and the product's own words are upright. This is how a chart sets soundings and the names of water.

**The Tabular Rule.** Figures are tabular everywhere (`font-variant-numeric: tabular-nums` on the root), so counts and pings hold their columns while they change.

**The Label Rule.** Uppercase with 0.04em tracking is for 11px labels of a column, a term or a block, and nothing larger.

## Layout

The launcher is a fixed frame, not a page. A two-column grid: a 68px rail of land on the left and the stage on the right, over a 28px status bar that spans the full width. The stage is itself two columns: the content column on water, and a 320px detail panel on land. Settings takes the full stage. The console is laid over the lower part of the stage (58% of its height, at most 460px, at least 220px) and slides up from the bottom edge.

Nothing scrolls at the window level; each region scrolls on its own. Inside the content column the toolbar (52px), notices, and the list foot (30px) keep their height and the table takes the rest. The table uses a fixed layout: 40px for the favourite, 150px for players, 78px for ping, the name taking what is left. Column headers are sticky, 30px tall.

Density is set by a few fixed heights: rows 48px, controls 32px (the wide action in the detail panel 38px, text fields 34px), keycap and icon buttons 28px. Spacing is small and uneven on purpose: 6px between an icon and its label, 8px inside cells, 10px between toolbar items, 16px as the content gutter, 18px as the panel's padding and the gap between its blocks, 26px between settings fields.

The window's minimum is 940px. Below 1060px the detail panel narrows to 280px, the filter checkboxes keep their boxes and lose their visible labels, the players column and its scale bar shorten (124px, 88px), and the depth key drops its caption.

The site is a single reading column, 760px at most with 22px side padding, 52px between sections. Below 560px its heading drops to 1.625rem and the copy button moves under its address.

## Elevation & Depth

Flat. Depth is said by ground, not by shadow: water is the floor, a raised step marks hover or an inset control, land is the chrome beside it, and a hairline separates one from the other. There are no cards and no lifted surfaces.

### Shadow Vocabulary
- **Console cast** (`box-shadow: 0 -18px 40px -12px rgba(0, 0, 0, .7)`): the one shadow in the system. A dark cast above the console where it overlies the list, under its 1px magenta top edge.
- **Selection edge** (`box-shadow: inset 0 0 0 1px` in Chart Magenta): not a shadow in effect; it draws the outline of the selected table row.

### Named Rules
**The One Overlay Rule.** Only a surface that slides over another casts a shadow, and the cast is black, never coloured. Nothing glows.

## Shapes

Square, eased by 2px. Every control that has a corner uses the same 2px radius: buttons, fields, checkboxes, chips, keycaps, soundings, the current rail item. Structural boxes have no radius at all: panels, the facts strip, the master-list rows, the scale bar, the depth key, the site's note and code blocks. The only round shape is the 8px status lamp.

Edges are 1px hairlines throughout. A dashed 1px line means absent: a server that did not answer, an empty master list. Icons are inline line drawings on a 20-unit grid, 1.5px stroke, round caps and joins, no fill; they are drawn at 18px, 16px inside buttons and 13px inline. The favourite star fills when on.

Gradients are not used to fill surfaces. Two things are gradients by nature and stay so: the logo mark (magenta to coral to orange) and the ruled ticks of the scale bar.

## Components

### Buttons
Plain, low and exact: a button is a labelled rectangle on its ground.
- **Shape:** 32px tall, 12px side padding, eased corners (2px), 1px border, 13px label at weight 500, optional 16px icon with a 6px gap.
- **Default:** Land Raised with a Land Rule border and Ink label. Hover lightens the border to Ink Faint; active drops the fill to Land; disabled sets the label in Ink Faint.
- **Primary:** Chart Magenta fill with On Magenta label at weight 600. Hover lightens the fill, active darkens it. Disabled falls back to the default button's disabled look, so no dead magenta is shown. One per view; in the detail panel it is full width and 38px tall with a 14px label.
- **Danger:** no fill, Light Coral border and label; hover adds a dark coral ground. Used for Disconnect.
- **Icon button:** 28px square, no border until hover. **Link button:** Magenta Ink, underlined with a 2px offset, Ink on hover.
- **Transitions:** colour, background and border over 150ms. A busy button turns its icon (0.9s, linear).

### Chips
- **Style:** resource names in 12px mono, Ink Soft, in a 1px Land Rule box with eased corners and 2px by 7px padding. No fill, no state; they are read, not pressed.
- **Tags** in a row are not chips: they are plain italic Ink Soft text separated by an 8px gap.

### Cards / Containers
There are no cards. Regions are grounds divided by hairlines.
- **Panel:** Land ground, a 1px Land Rule on the side it meets water, 18px padding, 18px between blocks.
- **Facts strip:** three equal cells in a 1px Land Rule frame with dividers between them; an 11px uppercase term over a 15px italic 600 figure.
- **Block:** an 11px uppercase heading in Ink Faint, with an optional count at its right, over a list whose rows are divided by Land Rule.
- **Notices:** a full-width band under the toolbar, 7px by 16px padding, tinted ground with matching rule and text: amber for a notice, coral for errors.

### Inputs / Fields
- **Search:** 32px, Water Raised with a Water Rule border, leading search icon in Ink Faint, trailing keycap. The frame, not the inner field, shows focus: its border turns Magenta Ink and its icon turns Ink.
- **Text field:** 34px, Water ground, Land Rule border, eased corners, 13px mono for addresses and the UI face for the player's name. Focus turns the border Magenta Ink with the ring drawn on the border.
- **Checkbox:** 14px box, Ink Faint border on Water; checked it fills Chart Magenta with an On Magenta tick.
- **Error:** a 12px line in Error Ink under the field.
- **Focus, everywhere:** a 2px Magenta Ink outline, offset 1px (2px on the site), on keyboard focus only.

### Navigation
- **Rail:** 68px of Land with a Land Rule on its right. The logo mark at 30px on top, then stacked items; Console and Settings sit at the foot.
- **Rail item:** an 18px icon over an 11px label, Ink Faint. Hover: Ink on Land Raised. Current page: Ink on Magenta Wash with a 1px Chart Magenta border. The Console item is a toggle, not a page: when open it is Ink on Land Raised with an Ink Faint border, without magenta.
- **Status bar:** 28px of Land along the bottom, 12px Ink Soft text. It opens with the lamp: hollow when idle, pulsing Light Orange while connecting, solid Chart Magenta when connected. Key hints sit at its right as keycaps.

### Server Table
- **Header:** sticky, 30px, 11px uppercase labels that are buttons; the sorted column's label turns Ink and gains a small triangle. Figures columns are right-aligned.
- **Row:** 48px, divided by Water Rule. Hover is Water Raised. Selected is Magenta Wash with a 1px Chart Magenta outline. An offline server's name and tag line drop to Ink Faint.
- **Name cell:** the name at 600 with an optional lock in Depth 2; beneath it a 12px line of italic tags and the address in mono Ink Faint.
- **Favourite:** a 28px star button, Ink Faint outline. As shipped, a favourite is a filled star in Magenta Ink.

### Sounding (signature)
Ping as a depth sounding: an italic tabular figure, 600 at 13px, centred on a 24px tint at least 50px wide with eased corners. The tint is the depth ramp step for the latency, with that step's own ink. No answer is a dashed Water Rule box holding a dash in Ink Faint; still measuring is a solid Water Rule box. The list's foot carries the key: six 34px by 16px swatches with their thresholds in the same italic.

### Scale Bar
Players as a chart's scale bar: an italic count over a 112px by 5px bar with a 1px Ink Faint frame and a tick every 14px. It fills with Ink as far as the server is full, and turns Light Coral when it is.

### Console
An overlay on a ground darker than Water, ruled along its top in Chart Magenta. A 34px head with an uppercase title, a hint and a close button; a mono log whose lines are an 80px time column in Ink Faint and the text; a 38px prompt bar on Water Raised with a Magenta Ink `>`. Line colour says who is speaking: Ink for the launcher, Depth 1 for scripts, Ink Faint for what was typed, Light Orange for warnings, Light Coral for errors. It slides up over 200ms on a long ease-out and leaves over 160ms; with reduced motion it simply appears.

## Do's and Don'ts

### Do:
- **Do** put content on Water and chrome on Land, and draw each hairline in its own ground's rule colour.
- **Do** take every blue from the depth ramp, and keep its meaning: paler is closer.
- **Do** set what a server reports about itself in italic, and names and the product's own words upright.
- **Do** keep figures tabular and right-align columns of them.
- **Do** use the 2px corner on controls and no radius on structural boxes.
- **Do** show focus with the 2px Magenta Ink outline, or on the frame of a composite field.
- **Do** pair Magenta Wash with a 1px Chart Magenta edge whenever something is selected.
- **Do** use a dashed hairline for absent or unanswered.
- **Do** respect reduced motion: every animation and transition is removed.

### Don't:
- **Don't** introduce a blue outside the depth ramp.
- **Don't** use Chart Magenta as a surface or for decoration; it marks selection, focus, the primary action and the connected state.
- **Don't** light coral or orange for anything that is not a live state or a fault.
- **Don't** add glow, coloured shadows or lifted cards. The console's black cast is the only shadow.
- **Don't** fill surfaces with gradients. The logo mark and the scale bar's ticks are the only gradients.
- **Don't** load a web font. System fonts only, by the owner's decision.
- **Don't** use uppercase above 11px, or italic for the product's own words.
- **Don't** round corners beyond 2px; the status lamp is the only circle.
