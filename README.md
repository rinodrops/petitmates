<p align="center">
  <img src="docs/screenshots/petit-mates-logo-wide.png" alt="Petit Mates" width="600">
</p>

<p align="center">
  <a href="README.ja.md">日本語</a>
</p>

<p align="center">
  <strong>Desktop companions that live on your windows.</strong><br>
  Small reptiles that sit, sleep, climb walls, and wander between your app windows.
</p>

<p align="center">
  <img src="docs/screenshots/hero.gif" alt="Petit Mates in action" width="680">
</p>

<p align="center">
  <a href="https://github.com/rinodrops/petitmates/releases/latest">
    <img src="https://img.shields.io/github/v/release/rinodrops/petitmates?color=orange&label=Download" alt="Latest Release">
  </a>
  <img src="https://img.shields.io/badge/macOS-13%2B-blue" alt="macOS 13+">
  <img src="https://img.shields.io/badge/Windows-11-blue" alt="Windows 11">
  <img src="https://img.shields.io/badge/built%20with-Rust-orange" alt="Built with Rust">
</p>

---

## Characters

<table>
<tr>
<td align="center" width="33%">
  <img src="docs/screenshots/char-bearded-dragon.png" alt="Bearded Dragon" width="180"><br>
  <strong>Bearded Dragon</strong><br>
  <em>Energetic explorer. Quick to move, keen to investigate every corner.</em>
</td>
<td align="center" width="33%">
  <img src="docs/screenshots/char-pond-turtle.png" alt="Japanese Pond Turtle" width="180"><br>
  <strong>Japanese Pond Turtle</strong><br>
  <em>Alert and active. Quick to move once it's checked the surroundings — easily startled, but brave.</em>
</td>
<td align="center" width="33%">
  <img src="docs/screenshots/char-leopard-gecko.png" alt="Leopard Gecko" width="180"><br>
  <strong>Leopard Gecko</strong><br>
  <em>Dreamy night owl. Vague and unhurried, perpetually a little uncertain about everything.</em>
</td>
</tr>
</table>

Even pets of the same species have [individual personalities](#personality). One leopard gecko may peek out of its shelter more often, while another stays out longer each time it explores.

## What They Do

All three characters live system-wide — on top of your app windows and the desktop, not inside any one application.

In a vivarium, a pond turtle can stroll right under a bearded dragon [basking on a branch](#climbing-branches).

| Animation                                 | Preview                                            |
| ----------------------------------------- | -------------------------------------------------- |
| Drop in from above, stand up, look around | ![fall-land](docs/screenshots/fall-land.gif)       |
| Walk along window edges                   | ![walk-top](docs/screenshots/walk-top.gif)         |
| Peek down over the edge                   | ![peek-down](docs/screenshots/peek-down.gif)       |
| Climb up the wall                         | ![climb-wall](docs/screenshots/climb-wall.gif)     |
| Jump between windows                      | ![window-jump](docs/screenshots/window-jump.gif)   |
| Fall off the edge in surprise             | ![shocked-fall](docs/screenshots/shocked-fall.gif) |
| Stroll along the desktop floor            | ![floor-walk](docs/screenshots/floor-walk.gif)     |
| Fade when your cursor hovers              | ![hover-fade](docs/screenshots/hover-fade.gif)     |
| Grab and drop onto any surface            | ![drag-drop](docs/screenshots/drag-drop.gif)       |

They sit, lie down, fall asleep, turn their heads, open their mouths — and occasionally decide to visit a different window on their own.

## Speech

Characters occasionally say something. A small speech bubble appears above them — no demands, just a passing thought.

![speech](docs/screenshots/speech.gif)

| Trigger     | When it fires                                                                                   |
| ----------- | ----------------------------------------------------------------------------------------------- |
| Random      | Every minute or two, drawn by weighted chance                                                   |
| Time of day | Certain lines appear only in the morning, at noon, late at night, etc.                          |
| Weather     | Reactions to sunny, cloudy, rainy, or snowy conditions — requires a city setting in `user.toml` |
| Hour change | A brief remark exactly when the clock turns to the next hour (e.g. midnight)                    |
| Events      | A word at startup, on landing, or other moments                                                 |

## System Requirements

| Platform | Requirement                                                 |
| -------- | ----------------------------------------------------------- |
| macOS    | macOS 13 Ventura or later (Apple Silicon or Intel)          |
| Windows  | Windows 11, x86-64 / Arm64                                  |

Screen Recording permission is **not** required. Characters navigate using public window geometry APIs only.

## Installation

### macOS

1. Download the DMG for your Mac from [Releases](https://github.com/rinodrops/petitmates/releases/latest):
   - **`Petit-Mates-vX.X.X-darwin-arm64.dmg`** — Apple Silicon
   - **`Petit-Mates-vX.X.X-darwin-x86_64.dmg`** — Intel
2. Open the DMG and drag **Petit Mates.app** to your Applications folder.
3. Launch. A menu bar icon (🦎) appears.

### Windows

1. Download the ZIP for your PC from [Releases](https://github.com/rinodrops/petitmates/releases/latest).
   - **`Petit-Mates-vX.X.X-windows-x86_64.zip`** for Intel or AMD
   - **`Petit-Mates-vX.X.X-windows-arm64.zip`** for Arm processors such as Snapdragon
2. Extract the complete ZIP into a writable folder. Keep the launcher, **`Update.exe`**, **`.portable`**, and the **`current`** folder together. Settings is inside **`current`**.
3. Run **`Petit Mates.exe`**. A system tray icon appears.

## Software updates

Release builds check for updates once a day. An arrow on the menu bar or tray icon means a newer version is available. Choose the version in the menu to review the changes. Only after you confirm will Petit Mates download, verify, replace the app and Settings, and restart. Close Settings and vivarium windows first. Profiles and saved vivariums stay in your application data folder.

Use **Check for Updates…** to check manually. **Automatically Check for Updates** applies to this device only. Install the first version with this feature manually.

[Release signing instructions for maintainers](docs/desktop-updates.md)

## Usage

### Menu Bar / System Tray

- **Settings…** — Edit display, characters, individual pets, speech, and weather. Apply changes while your pets keep moving. Petit Mates stays open. On both macOS and Windows, **OK** saves and closes the window. **Apply** saves all tabs and keeps the window open. **Cancel** discards changes since the last save.
- **Open Settings File** — Hold **Option** (macOS) or **Alt** (Windows) while opening the menu to edit `user.toml` in your text editor instead (restart the app manually to apply).
- **Pets** — Add a pet to Free Roam or move pets together.
- **Vivarium** — Show or hide the vivarium, choose a display for Wallpaper Mode, or open the Vivarium Library.
- **About** — Version info.
- **Quit** — Exit the app.

### Free Roam and Vivarium

| Action           | macOS    | Windows     |
| ---------------- | -------- | ----------- |
| Pick up and move | ⌘ + drag | Ctrl + drag |

Drop anywhere — onto a window edge, a wall, or the desktop floor — and the character will land and continue from there. The left and right edges of a window accept a drop with the same ⌘ + drag (Ctrl + drag on Windows).

### Pet and glass controls

Move your cursor over a character and it fades to 25% opacity, letting you interact with whatever is behind it.

Hold **⌘** on macOS or **Ctrl** on Windows and point at a visible pet in Free Roam or the vivarium. A white outline identifies the pet. As you drag, the outline turns cyan and a ring appears under the pet’s feet. On macOS, the pointer may stay an arrow while another app is active. Drag through the glass to move that pet between Free Roam and the vivarium. A marker inside the vivarium shows where the pet will land. Over water, a turtle can settle on the bottom and a bearded dragon lands on the nearest dry foothold. The vivarium stays open when its last pet leaves.

Hold **⌘** or **Ctrl** over the glass to see the local date and time and choose **Auto**, **Day**, or **Night**. Auto turns the lamps on at 07:00 local time and off at 18:00. Choosing Day or Night overrides the light cycle until you select Auto, switch vivariums, or restart. The clock always shows local time. To show only the controls, enable **Settings → Display → Hide the date and time on the glass**.

At night, bearded dragons and pond turtles mostly sleep, occasionally shifting position. A submerged turtle still comes up for air. Leopard geckos explore longer at night. Even during the day, they leave the shelter through its entrance and spend time outside between naps.

At the normal window level, **⌘ + click** or **Ctrl + click** exposed glass to bring the vivarium forward without moving it. Select another window to bring that window back to the front.

On macOS with Wallpaper Mode off, hold **⇧⌘** over exposed glass to lift a desktop-level vivarium to the normal window level. Drag to move it. Release the keys to return it to the desktop. If you release the keys during a drag, it returns when you release the mouse.

**⌘ + right-click** the outlined pet (**Ctrl + right-click** on Windows). Check the name or species at the top, then choose **Move to Vivarium** or **Return to Free Roam**. **Remove This Character…** asks for confirmation and removes that pet for this session. It keeps the profile and startup settings. You cannot remove the last pet.

<table>
<tr>
<td align="center">
  <img src="docs/screenshots/pet-menu-macos.png" alt="macOS pet menu" height="90"><br>
  <em>macOS pet menu</em>
</td>
<td align="center">
  <img src="docs/screenshots/pet-menu-windows.png" alt="Windows pet menu" height="90"><br>
  <em>Windows pet menu</em>
</td>
</tr>
</table>

Use the same shortcut on exposed glass to open the **Pets** and **Vivarium** menus. Adding a pet from the glass places it inside. Adding one from the menu bar or system tray starts it in Free Roam.

**Pets → Move All to Vivarium** moves each pet that has a suitable foothold. Even a leopard gecko can join the pond habitat if it has dry land. A hidden vivarium appears for this session when a pet moves in. **Return All to Free Roam** leaves the empty vivarium open.

### Vivarium Library

Open **Vivarium → Vivarium Library…** from the menu bar or tray. Choose **New Vivarium**, select a starting layout, and enter a name, width and height. To save a variation, select an existing vivarium and choose **Copy selected layout** in the creation window. Use the width segments to filter the gallery. **Reorder** lets you drag cards or use Earlier and Later. Other sizes keep their places.

Select a card and choose **Switch to This Vivarium**. Each resident is placed on a usable foothold in the new layout. Pets in Free Roam stay on the desktop. **Vivarium → Show Vivarium** controls visibility for this session. **Settings → Display → Show Vivarium at startup** sets the next launch preference.

Enable **Settings → Display → Startup pet placement → Restore last placement** to remember whether each startup pet was in the vivarium or in Free Roam. Named pets keep their placement when renamed or reordered. Unnamed pets use numbered slots within their species. With this setting off, or for a new pet, placement follows the active habitat. A returning resident starts on a suitable foothold in the current layout. If the vivarium starts hidden or has no suitable foothold, the pet starts in Free Roam for that launch and keeps its remembered placement.

### Climbing branches

Choose **Vivarium Library → + New Vivarium → Climbing branches**. Start with a width of at least 90 cm and a height of at least 45 cm. **Set the height to 60 cm or more when you create the vivarium** for an extra leafy perch. Raising the ceiling later keeps the same furnishings. You can add branches to any saved layout in the editor.

By day, a bearded dragon may climb the trunk to bask under the lamp. An active pond turtle might follow it up. At night, look for leopard geckos exploring the lower branches. Other pets can walk along the floor beneath a resting neighbor.

**Watch for a pet peeking over the edge.** When there’s a clear landing, a bearded dragon may jump down to a lower branch or the ground. Once in a while, a pond turtle hesitates, slips, lands upside down, and rights itself. Most of the time, pets retrace their steps.

- **Add a basking rock.** In **Edit Vivarium… → Add prop → Rocks and ledges**, choose **Climbable sandstone cliff** or **Climbable slate outcrop**. Place it upright on dry ground at its original size. Dragons and turtles can climb the face, rest on the shelf, and climb back down. Other pets can walk in front. Aim a basking lamp at the shelf for a sunny spot, or connect a branch to a white dot on the shelf.
- **Connect the branches.** In **Edit Vivarium… → Add prop → Wood and branches**, place one end of a **Climbing log** or **Climbing trunk** on the ground. Line up a white dot with one on a **Canopy perch**. Existing wood props keep their original behavior.
- **Check the route.** Select a climbing prop to see its connections. A solid line marks a route that at least one species can use. Dashed segments are blocked or disconnected. Leave room for the pet between the branch and the lights or glass.
- **Place a pet on a branch.** Hold ⌘ on macOS or Ctrl on Windows, drag the pet near the middle of a perch it can reach, and release.
- **Add branches by the water.** Start with **Pond and basking bank**. Set the log or trunk on dry land and connect it to a perch. Keep a clear path so a turtle can surface for air and walk up the bank.

### Wallpaper Mode

Choose one display under **Vivarium → Wallpaper Mode** to fill it with the scene behind your desktop icons. The frame and glass reflections disappear. Wallpaper Mode starts **Off** and remembers the selected display only on this device. Your system wallpaper stays unchanged and shows through transparent backgrounds.

The entire vivarium fits at the bottom center of the available space, clear of the Dock or taskbar. It keeps its proportions. The scenery extends above and to the sides. Where there is room, plants or driftwood mark where pets turn back. You can drop pets only inside the vivarium.

Ordinary clicks pass through to the desktop. Hold **⌘** on macOS or **Ctrl** on Windows over the vivarium to interact with pets or change the light cycle. If there is no room to drag a pet outside, choose **Return to Free Roam** from its menu.

You cannot move or resize the vivarium in Wallpaper Mode. Editing temporarily restores the glass window until you apply or cancel your changes. Choose **Vivarium → Wallpaper Mode → Off** to restore the previous position and the latest saved zoom and stacking order. Disconnecting the selected display returns the vivarium to a window on an available screen.

### Editing a vivarium on macOS and Windows 11

Choose **Vivarium → Edit Vivarium…** from the menu bar or system tray to pause the residents. Click a prop in the vivarium or choose it from **List** in the inspector. The selected prop gets a white outline. Use the list to select overlapping props. Drag the prop to move it, or use the inspector to flip it horizontally, rotate it, scale it (50–150%), or remove it.

- **Add prop** opens the full catalog. Choose a prop from **All** or a category, then click inside the vivarium to place it. **Back** returns to your selection without losing edits.
- In the pond, **Ground** lets you put the pool on the left or right and adjust the water level, sand thickness, and bank profile in centimeters. Props keep their horizontal positions when you switch sides.
- Choose **Ground → Sand + ramp** in a 90 or 120 cm pond to join a sandy bank to a stone platform. Adjust both banks, the platform, and the water depth. The ramp keeps a horizontal run of 19.4 cm and leaves at least 12 cm of flat pool floor inside the glass. Choose **One bank** to return to the original shoreline.
- **Environment** previews day or night lighting for this editing session only. **Backdrop** previews clear glass and five landscapes, including Australian open woodland, a Hubei rice-field pond, and Pakistani rocky scrub.

Each drag or slider adjustment counts as one undo or redo step. **Apply** checks the routes for the current residents, saves the layout, and resumes the animals. If a turtle cannot surface and reach land or a bearded dragon lacks a connected dry path, the editor stays open so you can adjust the layout. **Cancel** or closing the panel restores the previous layout.

In **Settings → Display → Vivarium Zoom**, drag the value or type a multiplier from 0.25× to 2× (25–200%). The default is 0.5× (50%). Zoom scales the glass, props, and residents together on this device. It preserves the saved dimensions, walking surfaces, and Free Roam pet size. Hiding the vivarium pauses its residents until you show it again.

When the pointer rests over the vivarium in **normal** or **front**, the entire cage fades to 10% opacity. Clicks still reach the window behind it. Move the pointer away to restore the view, or hold **⌘** on macOS or **Ctrl** on Windows to restore it immediately. Editing and **desktop** keep full opacity. To turn off fading, enable **Settings → Display → Keep the vivarium fully visible on hover**.

The width presets are 45, 60, 90, and 120 cm. A new **Climbing branches** vivarium requires a width of at least 90 cm. Changing the vivarium width lays more or less sand across the bottom while props and animals keep their scale. Outside the editor, hold Command (macOS) or Ctrl (Windows) and drag an empty part of the glass to move the vivarium. Its outline brightens as you drag. Drag an edge or corner with the same key to resize. White lines indicate which edges will move. Release to save or press Esc to cancel the resize.

Place up to two basking lamps from **Add prop → Lighting**. Select a lamp and choose **Light** to adjust its horizontal position, suspension (0–9 cm), power (0–100 W), and beam angle (10–90°). Drag a ceiling lamp vertically to change its suspension. Set power to 0 W to turn it off. **Placement** contains the scale, rotation, flip, and removal controls. **Apply** saves each lamp separately.

Turn on **Thermography** in **Light** or **Environment** to preview the combined effect on surfaces. The two readings follow the lamps from left to right. Click a reading to select its lamp. Night preview turns both lamps off. These illustrative temperatures are only for the editor and cannot predict real enclosure temperatures or safe equipment settings.

A ceiling-mounted basking lamp lights the warm end. A linear UVB fixture mounts on the left wall. Bearded dragons warm up under the lamp and cool down in the stone hide. The 90 and 120 cm sand habitats also include driftwood and a basking slate. Pond turtles lift their nose to breathe in the shallows and climb the ramp for a short bask.

In the habitat layouts (`assets/vivarium/dry.toml` and `pond.toml`), use `mount = "ceiling"` or `mount = "wall"` for a fixture. For a wall mount, `h_anchor` selects the side. Both mounts measure `y` down from the ceiling.

### Sync vivariums and pet profiles between devices

Use a file synchronization service such as Syncthing to replicate a dedicated local folder between devices.

1. On the first device, open **Settings → Sync**, enable sync, and choose an empty folder. Select **Apply** to save the connection settings.
2. Select **Open Sync Status**, review the preview, and confirm. You can also open Sync Status from the menu bar or tray.
3. Wait for the library to reach the second device. Repeat these steps there, choosing the folder that now contains the library. You can match existing pets individually or keep same-name pets separate.

**Settings → Sync** shows the connection, last successful sync, pending items, and conflicts. **Sync now** uses the saved connection. Incoming changes to pet profiles wait until Settings closes so your edits are preserved.

**Update all synced devices to v2.3.0 or later before using Climbing branches or the new climbing props.** Version 2.2.0 and earlier cannot load the new template or props.

Update both devices before syncing personalities. Version 2.1.0 holds profiles with personality adjustments as pending. Renaming or recoloring the same pet on that version can cause a conflict.

Saved vivariums, layouts, named profiles, colors, personality adjustments, and list order travel between devices. Each device keeps its selected vivarium, display settings, startup counts, and residents. A received profile is available in Settings and is used on the next launch. Use **Sync Status…** to review concurrent versions or apply an update to the current vivarium after its residents’ footholds have been checked. Switch to another vivarium before accepting deletion of the current one. You can disable sync in Settings and continue using your local library.

### Moving pets on Windows 11

Choose the pond in **Vivarium Library**, then use **Pets → Move All to Vivarium** to bring the turtle and dragon inside. **Pets → Return All to Free Roam** releases its residents.

### Individual Pets

Open **Settings → Pets** to save named profiles and reorder them for each species. At startup and when you add a character, Petit Mates uses the first profile of that species that is available. Dismissing a pet makes its profile available again. When every named profile is already out, a bearded dragon or pond turtle uses a randomly chosen preset from the same palette.

For a bearded dragon, choose **White Sand** for an ivory coat with sand markings and a hint of orange below the ear. This color is available by selection only.

Choose **Original** to restore the artwork, or open **Custom…** to edit hue, saturation, and value and watch the preview. Pond turtles have separate shell and skin colors.

#### Personality

Expand a pet's row in **Settings → Pets**. Each new profile gets a personality automatically. Existing profiles get one the first time you launch the app after upgrading. Values tend to fall near the center. The center (0) is the species default, so a naturally active species will still be active at 0.

- **Activity** affects how often a pet gets moving. A more active gecko tends to take shorter rests in its shelter.
- **Curiosity** influences where a pet explores. A more curious pond turtle is more likely to try a different landing when it has a choice.
- **Boldness** affects Vivarium only. Bolder geckos tend to stay out longer, and bolder dragons and turtles spend more time basking.
- **Agility** affects how quickly a pet moves.

Activity, Curiosity, and Agility also apply in Free Roam. Sleepiness follows the species setting. The same pet can take a different route or rest for a different length of time on each trip.

Use **↺** to reset one slider, **Randomize** to generate a new combination, or **Restore species defaults** to set all four sliders to 0. These controls affect only the expanded pet. Choose **OK** or **Apply** to save. A reset stays at 0 when you reopen Settings.

Named pets keep their personalities through renames, reordering, and restarts, even when two pets have the same name. An unnamed pet gets a personality when it appears and keeps it as it moves between Vivarium and Free Roam. Removing that pet discards its personality.

## Customization

### User settings (`user.toml`)

Open **Settings…** from the menu bar / system tray. The settings window edits `user.toml` in your application data folder:

- macOS: `~/Library/Application Support/PetitMates/user.toml`
- Windows: `%LOCALAPPDATA%\PetitMates\user.toml`

You can change character size, speech bubble font size, speech language (`os` / `en` / `ja`), how many of each built-in character spawn at startup (0–5 per species), speech on/off and interval, and weather (city name). Frame rate is set separately for AC power and battery (10, 15, 30, or 60 fps; defaults are 30 and 15) and switches when the power source changes. Choose **Apply** to save all tabs and keep adjusting the settings. **OK** saves and closes. **Cancel** or closing the window discards only edits made since the last successful save.

- **Now** — Names, colors, frame rates, speech, menu language, weather, and sync update in the current session. New speech uses the new language and font. Disabling speech clears existing bubbles.
- **When safe** — Pets finish the current climb or landing before changing Free Roam size. Personality changes guide future choices. The cage waits for an edit, resize, or transfer to finish. Zoom and stacking order in Wallpaper Mode apply when the glass window returns. The latest saved choice wins.
- **Next launch** — Startup counts, initial cage visibility, and startup placement leave current pets and their locations unchanged. Removing a saved profile leaves the pet on screen until you dismiss it. A new profile with the same name is a different pet.

If a save fails, correct the draft and try again. If another writer changed the same field or the connection was interrupted, reopen Settings from Petit Mates and check the saved values before editing again. Independent changes such as moving the cage are preserved.

The **Characters** tab sets startup counts in `[characters]` (`bearded_dragon`, `pond_turtle`, `leopard_gecko`). At least one count must be greater than zero in the Settings UI. If `user.toml` is edited manually with all three at `0`, exactly one Bearded Dragon still spawns at startup (engine fallback). Adding a pet from **Pets** or choosing **Remove This Character…** leaves startup counts unchanged.

If you edit `user.toml` in a text editor (Option/Alt + menu), restart the app yourself to apply changes. Counts above 5 are clamped to 5 on load.

### Character behavior (`behavior.toml`)

Each species has separate defaults for Free Roam (`[personality]`) and Vivarium (`[vivarium_personality]`) in its bundled `behavior.toml`. Each slider step adjusts the corresponding default by 0.01. Individual adjustments are saved with the pet, while species overrides stay on the device.

To give bearded dragons a drop reaction on Windows, open or create `%LOCALAPPDATA%\PetitMates\bearded_dragon\behavior.toml` and add the following entry. Create the `bearded_dragon` folder if needed.

```toml
[[reaction]]
trigger = "dropped"
animation = "walk"
```

Save the file and restart Petit Mates. Hold Ctrl and drag a bearded dragon onto a window edge or the desktop floor. When you release it, the walk animation plays once before the pet resumes its normal behavior.

### Windows — parameter overrides

Advanced users can place a params file next to the executable to override any behavior parameter. The file is hot-reloaded while the app is running.

```
Petit Mates.exe
bearded_dragon_params.toml   ← optional override
pond_turtle_params.toml      ← optional override
leopard_gecko_params.toml    ← optional override
```

If no override file is present, built-in defaults derived from personality are used.

## Release Notes

### v2.3.0

**Pets can now climb branches in Vivarium.** A pond turtle can stroll beneath a basking bearded dragon, then decide to climb the trunk too.

- **Try Climbing branches.** Choose **Vivarium Library → + New Vivarium → Climbing branches**. Set the height to 60 cm or more when you create it for an extra leafy perch.
- **Watch the branch tips.** A bearded dragon may jump down to a lower perch. Once in a while, a pond turtle slips, lands upside down, and rights itself. After dark, look for leopard geckos on the low branches.
- **Build a route in a saved vivarium.** In **Add prop → Wood and branches**, connect a Climbing log or Climbing trunk to a Canopy perch. Pets use the same routes in the glass window and in Wallpaper Mode.
- **If you sync vivariums,** update all devices to v2.3.0 or later before using the new template or props.

### v2.2.0

**Each pet has its own personality.** If you have two leopard geckos in the same vivarium, compare how soon each one comes out of its shelter and how long it stays outside.

- **Get to know your pets.** Existing profiles receive a personality automatically. Named pets keep theirs across restarts. Unnamed pets keep theirs while they move between Vivarium and Free Roam.
- **Adjust one pet.** Open **Settings → Pets** to change Activity, Curiosity, Boldness, and Agility. Boldness applies only in Vivarium. Choose **Randomize** for a new combination or **Restore species defaults** to return all four sliders to the center.
- **Save changes on macOS.** Settings now waits for you to save. **OK** saves and closes the window. **Apply** saves all tabs and keeps the window open. **Cancel** discards changes since the last save.
- **Update both devices before syncing.** Personalities now sync with named profiles. Version 2.1.0 puts profiles with personality adjustments on hold.

### v2.1.0

On macOS and Windows 11, choose **Vivarium → Wallpaper Mode** and select a display. Your vivarium fills the screen behind your desktop icons. Your system wallpaper stays unchanged and shows through transparent areas.

- **Keep the whole habitat in view.** The vivarium fits at the bottom center of the screen without stretching or covering the Dock or taskbar. Scenery fills the space around it. Where there’s room, plants and driftwood mark where pets turn back.
- **Interact with your pets.** Click desktop icons as usual. Hold ⌘ on macOS or Ctrl on Windows to drag a pet or switch between day and night.
- **Return to the window.** Choose **Vivarium → Wallpaper Mode → Off** to restore the previous position and the latest saved zoom and stacking order.
- **Lower CPU and memory use.** In both windowed and wallpaper modes, Petit Mates reuses drawing buffers and redraws the areas where pets move or water ripples. On macOS, Free Roam images load as needed.

### v2.0.0

**Vivarium** brings a glass habitat to macOS and Windows 11 alongside Free Roam. Open **Vivarium → Vivarium Library…** and try **Pond and basking bank** to see a turtle surface for air while a bearded dragon explores the dry bank.

- **Move pets.** Hold ⌘ on macOS or Ctrl on Windows and drag a pet through the glass. Right-click with the same key for that pet’s menu.
- **Edit the habitat.** Place, turn, flip and scale props directly in the vivarium. Shape the banks, set the water level and pick a backdrop. Adjust two basking lamps and preview simulated surface temperatures.
- **Watch the daily routine.** Hold ⌘ or Ctrl over the glass to see the clock and choose Auto, Day or Night. Leopard geckos explore longer after dark.
- **Save layouts.** Create or copy vivariums, filter by width and reorder them. Switching layouts keeps pets inside or outside. Turn on **Restore last placement** to restore each startup pet’s location next time.
- **Sync devices.** Share saved vivariums and named profiles through a synced folder. Each device keeps its own active vivarium and zoom (25–200%).
- **Meet White Sand.** Choose this new coat for your bearded dragon in Settings.
- **Desktop updates.** Windows 11 now has native Arm64 and x64 packages. Pets and speech bubbles follow the display scale across monitors. On both platforms, review available updates in the menu and confirm before downloading.

### v1.2.0

- Windows speech bubbles follow the speaking pet's display scale. The text uses the font size set in Settings, and the bubble fits above or below the pet.
- On Windows, placing a pet on a window edge or the desktop floor with Ctrl-drag now plays its configured `dropped` animation once before it settles, just as on macOS.

### v1.1.0

- The **Pets** tab lets you name and reorder individual profiles by species. Petit Mates uses available profiles in list order at startup and when you add a character.
- Bearded dragons and pond turtles have preset palettes and custom hue, saturation, and value controls with live previews. Pond turtles have separate shell and skin colors. When the named profiles are in use, additional dragons and turtles pick colors from their species' palettes.
- Built-in coat masks are prepared during the build to reduce startup work. Pond turtles keep their shell color while climbing.
- Petit Mates reloads saved changes when the Settings window closes. On Windows, select **OK** to save and close.

### v1.0.1

**Fixes**
- macOS: a character sitting on a window no longer stays behind that window after you bring the window forward. It may slip behind for a moment, then returns to the front.

### v1.0.0

**Settings**
- Frame rate can be set separately for AC power and battery: 10, 15, 30, or 60 fps. Defaults are 30 on AC and 15 on battery. The rate switches when the power source changes.

**Characters**
- Characters can sit on the left and right edges of a window. Pick one up with ⌘ + drag (Ctrl + drag on Windows) and drop it on a side edge.

### v0.7.1

**Fixes**
- Characters no longer warp to the wrong corner after turning around on `WindowTop` — fixed using position-based edge detection instead of facing direction
- `⌥⌘+right-click` context menu now opens reliably on macOS — a `FlagsChanged` monitor eliminates the ≤100 ms polling delay that could prevent the menu from appearing
- Surface candidates are now restricted to the primary screen, preventing characters from being placed on off-screen geometry in multi-monitor setups
- macOS: panel z-order and floating window level corrected for characters sitting on window surfaces

### v0.7.0

**macOS distribution**
- Releases ship **two DMGs** — `darwin-arm64` (Apple Silicon) and `darwin-x86_64` (Intel) — instead of a single universal build. Download the file that matches your Mac (see [Installation](#installation)).

**Settings**
- **Characters validation** — In the Characters tab, at least one startup count must stay above zero. If two species are set to `0`, the third cannot be set to `0` either. Invalid combinations are not saved when you close the Settings window.
- Settings UI updated (Settings **v0.2.2**). If you edit `user.toml` by hand with all three counts at `0`, the engine still spawns one Bearded Dragon at startup (unchanged fallback).

### v0.6.0

**Settings**
- **Settings window** — Open **Settings…** from the menu bar (macOS) or system tray (Windows) to edit `user.toml` in the settings window. Change character size, speech bubble font size, speech language (`os` / `en` / `ja`), startup character counts per species (Characters tab), speech on/off and interval, and weather (city name).
- **Apply on close** — Closing the settings window **restarts** Petit Mates so settings load cleanly at startup (including sprite scaling and weather). This replaces an abandoned runtime hot-reload approach that could not reliably update character size.
- **Open Settings File** — Hold **Option** (macOS) or **Alt** (Windows) while opening the menu to edit `user.toml` in your text editor; restart the app manually to apply changes.

**Fixes**
- If `user.toml` cannot be read or parsed at startup, a one-time warning is shown and defaults are used instead of failing silently.
- Slider values saved as TOML floats (e.g. `300.0`) are accepted when parsing integer fields such as `sprite_size` and `font_size`.

### v0.5.0

**Performance**
- macOS CPU usage reduced from ~15% to under 6% at 3 characters: window list now cached with tiered refresh intervals (immediate when falling, 1.5 s on a window, 15 s on the desktop); redundant Cocoa calls skipped when sprite, position, and Z-order are unchanged; `NSImageView` reused across frames instead of being reallocated on every sprite change

**Fixes**
- Resting characters (sitting, lying, sleeping) on the same surface no longer stack on top of each other — they are nudged apart after each physics tick
- `sprite_size` in `user.toml` now correctly governs all aspects of character size — changing the value from the default 150 also adjusts physics calculations (desktop-edge clamping and character spacing)

### v0.4.0

- Leopard Gecko added as a third built-in character — dreamy, nocturnal, and perpetually a little uncertain
- `behavior.toml` system: per-character animation triggers (`[[behavior]]`) and interaction reactions (`[[reaction]]`)
- Personality system (`[personality]` in `behavior.toml`): each character's speed, curiosity, and sleep tendencies are defined by four values rather than raw parameters
- Each character now has a distinct voice — Bearded Dragon is direct and upbeat, Pond Turtle is alert and energetic, Leopard Gecko is dreamy and vague

### v0.3.2

- The macOS menu bar menu and Windows system-tray menu now show non-interactive items for the current location (📍 city name with geocoding status: ✓ / resolving... / not found / unavailable) and weather (e.g. ☀️ Sunny, 22.5°C). Hidden when weather is disabled in `user.toml`.

### v0.3.1
- Fix: menu bar icon now reliably appears on macOS 26 — status item is registered before heavy initialization
- Fix: `autosaveName` set to a stable string, preventing duplicate Control Center entries on each launch
- Fix: geocoding (Open-Meteo) moved to background thread, eliminating startup stall on slow networks

### v0.3.0
- Characters walk with a natural bouncy gait (vertical oscillation)
- Characters occasionally break into a run when hurrying between locations
- Window-to-window jumps now follow a physically realistic parabolic arc
- Engine: animation frames and playback modes configurable per character in `manifest.toml`

### v0.2.0
- Speech bubbles with random, time-of-day, weather, and event triggers
- Weather API integration (Open-Meteo) — reactions to current conditions

### v0.1.0
- Initial release

## License

MIT — see [LICENSE](LICENSE) for details.

---

<p align="center">
  Made with Rust · macOS + Windows · © 2026 Rino, eMotionGraphics Inc.
</p>
