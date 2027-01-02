# Changelog

What changed in each version of Gho, newest first.

## 2.3.0 (2027-01-02)

### Right-click menu

- Cut, Copy, Rename and Delete are a strip at the top, where the pointer already is. The scissors snip when you point at them.
- **Open with** lists the programs for a file right in the main menu.
- **More options** is sorted: what you can do with the file, then your programs, then Windows' own entries. Commands Gho already has are left out.
- Show in Windows File Explorer, Create shortcut and Copy relative path moved to **More options**. ZIP files no longer offer to be compressed again.
- Drag a pinned command to any place in the menu. It stays there in the menus of files and folders alike; Esc puts it back.

### Home

- Recent files lists the files you opened in Gho, last opened first. A switch next to the heading and one in Settings hide the list. If Gho's history is off, Home says so and can turn it on.
- Right-click Desktop, Downloads, Documents, Pictures, Music or Videos to change the color of its icon. The ring at the start of the row brings the original color back.
- In Settings > Search, the history switch and "Clear history" also work while searching the whole PC is off.

### Picking files for other programs

- The window says what to choose and for which program. Under the list, a tray shows a picture of what you picked with its name, type and size, and Open lights up once there is something to open.
- If something is wrong with your choice, the tray says what. The file type menu shows the endings each type covers.
- Buttons that have no use while picking, such as Delete, Paste and split view, are hidden.
- It stays quick in folders with thousands of files, also with all of them selected.

### Performance

- Changing folders no longer leaves a Windows handle open each time. They only went away when Gho closed, so they added up if it stayed open for days.

## 2.2.3 (2026-12-31)

### Updates

- **Download & Install** does the whole update: when the download is done, Gho installs it and restarts by itself with your tabs open. If files are still being copied or moved, it waits for them first.
- Settings > About has one big update button at the top. It checks for updates, fills up while a new version downloads, and says what is going on underneath.

### Tabs

- Tabs grow to show a folder's whole name while there is room. They only get narrower, and cut names short, when many are open.
- The close button on a tab has a crisper X. When you point at it, the X turns red and a small, faint red disc grows out of it. Both fold back when you move away.

## 2.2.2 (2026-12-31)

### Icons

- File and folder icons are bigger in the icon view: they fill the same space as pictures do, programs' own icons included.
- File and folder icons in the Details view are a little larger, 21 px instead of 16. A new slider in Settings > Appearance > Text and size changes the size, and rows grow with large icons.
- The folder symbols move when you point at them, in the sidebar and in the menu where you pick them: the folder opens, the star spins, the heart beats, the rocket lifts off.
- Icons in right-click menus play their small animations again.
- Icons no longer show stray dots at their edge while they move.

### File operations

- What happened to your files is now told in one place, the button at the top right. After a delete, move, copy, extraction, or undo it opens for a few seconds with a few words, Undo, and an icon that acts out what happened: a file drops into the bin, a sheet splits off a copy, an arrow slides into a folder. The messages at the bottom of the window are gone.
- While something runs, the button shows the progress and speed. Click it for the list, with Pause and Cancel. A rename or new folder that takes long is listed there too.
- Errors appear below the same button, with Retry where that can help, and stay until you close them.

### Themes

- Dark is much darker: near black instead of charcoal, with slightly softer text.
- Dark gray is rebuilt. Its frame was brighter than your files; now the frame is the darker part, as in the other dark themes. If you liked the charcoal of the old Dark, Dark gray is now the closest.
- Midnight, Pine, and Plum are deeper too, with richer color.

## 2.2.1 (2026-12-31)

### Updates

- Gho now installs in your own user folder instead of Program Files, so updates no longer need approval from Windows.
- If you already have Gho, the next update moves it over and keeps your settings, saved passwords, search service, and taskbar and Start pins. Gho then offers to remove the old copy from Program Files, which needs approval one last time.
- Gho is now installed for one Windows account at a time. Other accounts on the same PC install it themselves.

## 2.2.0 (2026-12-31)

### Names

- A file name that is too long is shortened in the middle, like `Gemini_Gene…538gn.png`, so you still see how it ends and what type it is.
- Folders at the top of the sidebar show their name on two lines when it needs them.

### Sidebar

- Give a folder in the sidebar its own color and symbol: right-click it and pick them at the bottom of the menu. Only Gho shows them; the folder itself stays the same. Its tab and the path bar show them too.
- Drives show their name on a line of its own, a usage bar as wide as the row, and how much space is free.

### Tabs

- The open tab is one piece with the files below it: same color, no outline and no gap. It stays that way while you drag it along the strip, in split view and on Home, Settings and the Recycle Bin.
- The other tabs show their close button when you point at them.

### Scrolling

- Folders end right at their last file instead of scrolling on into empty space, and a folder whose files all fit does not scroll at all.
- Right-click menus and the dropdowns in Settings no longer scroll past their last item. One that fits does not scroll.

### Toolbar

- Split view has its own icon of two separate panes, and the preview and split buttons stand apart from the view buttons.

### Speed

- Folders with many programs, PDFs, videos or photo albums fill in faster: several of their icons and previews are now made at the same time instead of one after another.
- Going back to a folder of albums no longer reads their photos again.
- The icon and column views no longer add up the size of every folder on screen, which they never showed. A folder you select still gets its size.
- Gho no longer checks every installed font each time it starts.

## 2.1.4 (2026-12-26)

### Background blur

- The background blur slider goes smoothly from perfectly clear to frosted. Before, Windows had already blurred the picture heavily, so low values showed a double image and the rest hardly changed.
- Background transparency changes by the same amount with every percent, all the way to 100%, which lets more of the desktop through than before.
- Each slider changes one thing only: blur no longer changes how much you see through the window.
- The knob of every slider follows the pointer exactly, and grabbing it off-center no longer makes the value jump.
- The blur stays as big as the window while you resize it, and dragging transparency through 0% or switching the effect off no longer flashes.
- When transparency effects are off in Windows, the frame is solid, and Settings says why.
- New installs start with the background blur off. Switched on, it starts at 35% transparency and 60% blur.

### Liquid Glass

- Menus start at 40% on new installs. The strength you already use stays the same.

## 2.1.3 (2026-12-26)

### Safety

- Undoing a copy or move that went into a folder with the same name only takes back what was new. Before, undoing a copy sent the whole folder to the Recycle Bin, with the files that were already in it.
- "Replace" no longer loses a file when two of the files you copy or move have the same name.
- Delete, Cut, Copy, Rename and the other commands in the right-click menu always work on the item you right-clicked, also when a paste finishes while the menu is open.
- While search results are still coming in, the highlight stays on the file you picked, so Delete or Enter never hits another one that took its place.
- Enter and F2 leave a file alone that you took out of the selection with Ctrl+click.
- A damaged settings file no longer resets everything. Gho keeps every setting it can still read, or goes back to a copy from the last start, and puts the damaged file aside. A file another program has locked is waited for.
- Copying a folder from a server keeps both files when their names differ only in upper and lower case or in characters Windows doesn't allow.
- When the key of an SFTP server has changed, Enter no longer accepts it: you have to press the button. A new kind of key counts as a change too.
- Markdown files with thousands of quotes or lists inside each other no longer crash Gho.
- Searching inside PDFs uses far less memory with files made to use it up.

### Fixes

- The theme pictures in Settings show the accent color you chose.
- Text file icons have an outline, so you can see them in the Light theme.
- The last row in the Icons view lines up with the ones above.
- Properties opens over the Gho window, not on the main screen.
- A file stays selected when you decide not to change its extension after all.
- "Import as Gho settings" only shows up on settings files Gho exported. Others can still be imported in Settings.

## 2.1.2 (2026-12-26)

### Polish

- In a small window, in split view and beside the preview pane, the Name and Date modified columns give way, so sizes are no longer cut off at the edge.
- Names in the Recycle Bin line up, whether an item shows a picture or an icon.
- "Extract here" and "Extract to" have an icon in the right-click menu, like every other item.
- Long folder paths in tooltips wrap after a "\", not in the middle of "C:\".
- The Type column starts wide enough for "Markdown Document" on new installs.
- Quick Look leaves out "Previous / next" and "1 of 1" when there is only one item.
- Smart rename says "1 change" and "No changes yet".

### Fixes

- A folder typed as "c:\users" opens as "C:\Users", so its tags show there too.
- Pick files with Gho: typing "..", "C:", "folder/file" or "%USERPROFILE%" in the name box opens the right folder.
- Two dropped files with the same name, from different folders inside an archive, both arrive. Before, one could be lost.
- Win+E no longer swallows the next "e" you type after an administrator prompt or the lock screen came in between.
- When a rename fails, the item stays selected.
- After renaming a lot of files at once, the arrow keys work in the list right away.
- Fonts without a name inside, like ones taken out of a PDF, show a preview too.
- Thumbnails no longer leave copies behind in video memory while you scroll.

## 2.1.1 (2026-12-24)

### Font previews

- Press Space on a font file (.ttf, .otf or .ttc) to see its letters, numbers and a sample sentence in several sizes. Symbol fonts show their symbols. The preview pane shows them too, and nothing gets installed.

### Themes

- Dark is now the darker charcoal theme, and Dark gray is #464646. The names were the other way round. The color you already use stays the same, and new installs start with Dark.

### Settings

- The About icon turns over like a coin when you point at it. Before, only the tiny "i" moved and it was hard to see.

### Pick files with Gho

- The window opens at the size you left it, or maximized, also after you cancelled. Before, the size was only kept when you picked a file.

## 2.1.0 (2026-12-22)

### Pictures view

- New Pictures view: a wall of pictures in columns where each one keeps its own shape (very long screenshots show their top), with a heading for each month when sorted by date. It is beside Details and Icons, or press Ctrl+Shift+5.
- The Columns view is now off at first. Bring it back in Settings, under Sorting and view, with "Columns view".

### Address box

- Each folder and its arrow light up as one piece, the arrows are smaller, and Desktop, Downloads, drives and the like show the same icon as in the sidebar.
- When there is little room, folders in the middle of the path fold into "…" right away instead of every name being cut to a letter or two.

### Polish

- Home fills its width: the folder and drive cards line up on both sides.
- With the preview pane open or in split view, the Name column gives way so Size stays in view.
- The "1 selected" note sits on the list instead of covering the preview pane's details.
- Split tabs are wider, so both folder names can be read.
- Drives in a narrow sidebar always show their letter.
- The search suggestions box is only as tall as what is in it.
- Quick Look says why a video can't play in the middle of the window, without an empty bar below.
- The menu shown in Settings, under Context menu, matches the real right-click menu.

### Songs in Quick Look

- A new player: a large cover with the song's title, artist and album, and the buttons and waveform take the cover's color.
- The waveform shows both the loudest moments and how loud each part is overall. Point at it to see the time a click would jump to.
- Long file names get two lines, and a file that can't be played says why.

### Photos in Quick Look

- A photo's dimensions and file size are in the title bar, so less covers the picture, and the row of thumbnails shows up to seven.
- Photos sit in a slim frame with rounded corners until you zoom in or expand.
- A see-through picture that would vanish into the background, like a dark logo in the dark theme, gets a checkerboard behind it.

### Win+E

- Win+E opens Gho on PCs where Windows only hands it over while Gho runs. There, turning the setting on also keeps Gho in the background and starts it when you sign in.

## 2.0.1 (2026-12-22)

### Pick files with Gho

- When Discord, Chrome or another app asks you to choose a file, Gho can open instead of the Windows file window. It has a file name box, the app's file types, and Open and Cancel buttons. Turn it on in Settings, under Startup, with "Pick files with Gho".
- Pick several files at once where the app allows it, or a folder when it asks for one. Gho remembers the last folder for each app.
- Windows' own window still opens when an app needs something only that one has, and for saving files.

### Less memory

- Gho and its right-click menu helper together use about half as much memory of their own after opening. The graphics driver no longer starts dozens of helper threads for it, the threads that load thumbnails only exist while there is something to load, and the fonts are no longer kept twice.
- The helper that reads Windows' right-click menu gives its memory back until you open a menu.

### Menus

- The menus for tabs, the sidebar, drives and the title bar now have icons, like the menu for files. View, Sort by, Select all and More options have one too.
- Shortcuts in the tab menu are lined up on the right, and they follow the keys you set in Settings instead of always saying Ctrl+W.

### Files

- The Name column can get narrower when there is little room, so more of the other columns stay in view beside the preview pane and in split view.
- The View menu is shorter, and its switches all look the same.
- The creation date in the info list is written like the other dates.

### Settings

- Keyboard shortcuts say Page Up and Page Down, and their search box has a search icon like the one in Settings.
- Short descriptions no longer end with a period in some places and without one in others.

## 2.0.0 (2026-12-22)

### Faster launch

- Gho opens faster. It now prepares the graphics card while the rest of the window loads.

### Search

- Click the search box and it widens, with its options in one rounded card right below it. The card eases open, grows with what it shows and fades out when you leave.
- Pick a file type with one click: Folders, Docs, Images, Audio, Video, Archives, Code and Apps each have their own colored tile. Click it again to show everything.
- Size, date and searching inside files share one row, so the card is shorter.
- The highlight behind This folder, Subfolders and This PC slides to the one you pick. Clear sits next to the filters.
- The search box names the current folder again after you switch back to This folder.

### Tags and the address bar

- The tags card is smaller and calmer. A tag you set fills its row with its color, and one click sets or clears it.
- Point at a tag and click the pencil to change its name or color right where it is. A new tag starts with a color you haven't used yet.
- The address bar is one clean shape with a folder or drive icon in front, and the folder you're in stands out by its bold name alone.
- While you type a path, the folder list is narrower, lights up the letters you typed and shows the keys you can use.

### Smoother motion

- Tabs, Home and the Recycle Bin settle into place when you switch to them. Folders open instantly.
- In Settings, the highlight slides between categories and cards open and close smoothly. Arrows and switches move instead of jumping, and tooltips fade in.
- Everything stays still when animation effects are off in Windows.

### Liquid Glass

- The glass on buttons, sliders, switches and the view switcher bends and frosts what is behind it more like real glass. A thin light runs along its edge, and its colors split slightly at the rim.
- Pointing at the search box, buttons, folders in the path bar and sidebar items now lifts one clear pane of glass, with a soft light that glides after the pointer. Buttons give a little when pressed and spring back.
- Context menus and dropdown lists are now panes of the same glass, with a softer blur and a lit edge.
- Settings > Appearance > Liquid Glass has a slider for how strong the reflections are in each area: toolbar and search, sidebar, Quick Look, Settings and menus. At 0% an area has plain, flat controls.
- Reflections in the toolbar, search, Quick Look and Settings are softer by default.

### Faster picture thumbnails

- Folders of large PNG pictures, such as 4K screenshots, fill in several times faster and need less memory while they load.
- Large photos load faster on PCs with 8 or more logical processors. Thumbnails look exactly the same as before.

### Quick Look

- The controls over a photo are panes of glass that show the picture through them.
- The previous and next arrows look the same over every kind of file.
- The video player has play and sound icons in place of text buttons, and its corners are rounded.
- Buttons, dropdowns and key hints have a soft fill in place of an outline, here and in Settings.

### Lighter scrolling

- Scrolling a file list with the mouse wheel takes less work per frame, because Gho now redraws only the list while it moves.

### A cleaner look

- Buttons in dialogs, Properties, Settings and update messages have a soft fill in place of an outline, and they all answer when you point at them or press them.
- Cards on Home lose their outlines and light up like the rest of the app when you point at them.
- Progress bars glide forward instead of jumping. The Undo, Cancel and Close buttons in messages are larger and easier to hit.
- A folder that cannot be opened now shows its message in the same style as an empty folder.
- The Recycle Bin has the same view switch, empty message and glass menu as a folder.
- Menus for tabs, the sidebar, text boxes and the path bar are panes of glass like the main right-click menu.
- In the quick switcher and the view options, the highlight glides to the item you pick.
- Dialogs rise into place, and What's new versions open and close smoothly.
- The What's new page no longer repeats its name beside the tabs, so tabs stay where they were.
- Text boxes, filters and option chips have a soft fill, with an accent outline only while you use them.
- Messages show a check when something was done and an info icon otherwise.

### Settings

- Settings has a new layout. Every category has its own page with clear sections, and links at the top of the page jump straight to each one.
- The category list is a full-height panel in three groups, with Gho's version and update status at the bottom.
- Nothing is tucked away behind "more options" cards any longer.
- Pick a theme from pictures of all eight, and pick the accent and background colors from a row of swatches.
- Click anywhere on a row to turn a setting on or off, not only on its switch.
- Settings with two or three choices show them side by side.
- Sidebar and tabs, Sorting, Search, Context menu and Keyboard shortcuts have their own places in the list, with colored icons that move when you point at them. The icons in the rows of these pages, and more of the ones in right-click menus, move too.
- Search settings from the top of the category list.

### Right-click menus

- Folders in the sidebar and on Home have a full menu: open, new tab, new window, copy path, show in Windows File Explorer and Properties.
- Recent files on Home have a menu to open them, pick a program, go to their folder, copy their path or see their Properties.
- Recycle Bin menus can open and empty it. Right-click beside the items in it to select, restore or delete everything.
- Right-click a folder to paste into it, or any item to create a shortcut. Search results can take you to the file's folder.
- Right-click empty space in a folder to sort it or select everything.
- Tabs can move to a new window, copy their path or close the tabs to their right.
- Right-click a folder in the path bar for that folder's own menu, or middle-click it to open it in a new tab.
- Quick Look has a right-click menu for the file it shows.

### Drives

- Right-click a drive on Home or in the sidebar to open it in a new tab or window, copy its path, show it in Windows File Explorer or view its Windows Properties.
- Tabs show a drive icon at the top level of a drive and return to the folder icon inside its folders. Network drives have their own icon.

### Fixes

- The old Shelf is gone completely. It was already hidden, but Ctrl+Shift+A still added files to it without showing where they went. Files you had put there are untouched.
- Opening several selected folders at once now opens each in its own tab. Before, nothing happened.
- The menu key on the keyboard opens the menu for the selected file.
- Favorites in the sidebar keep working after you rename or move their folder in Gho.
- Recent files on Home no longer list files on this PC that were deleted or moved.
- "Go to link target" shows for the right item inside expanded folders.
- Right-clicking empty space in search results no longer opens the menu of another item.
- When you expand folders inside the list, their date modified now updates as soon as something is added or removed inside them. Before, the old date could stay until you refreshed.
- Dragging files out of a ZIP no longer freezes the Gho window during the drag.
- PDF previews run in a separate process, so a crash in the Windows PDF reader no longer closes Gho.

## 1.4.8 (2026-12-19)

### Photo Quick Look

- View photos in a smaller preview with more room for the image. The filename and image details appear together in a compact header.
- Browse nearby photos with the thumbnail strip or the side arrows. Floating controls fade away while you zoom or leave the pointer still, then return when you move it.
- Zoom smoothly even when you change direction mid-scroll. Fit the photo to the preview or expand the view for a closer look.
- Rotate photos left or right in the preview without changing the original files.

### Audio Quick Look

- Preview tracks in a compact player that adjusts to the available space. The waveform shows playback progress and lets you jump to a point in the track.
- Use the centered playback controls to play, pause or skip ten seconds in either direction. Elapsed time and track length sit below the waveform.
- Adjust the volume or mute playback. Gho remembers your audio preview volume and mute setting between sessions.

## 1.4.7 (2026-12-18)

### Paste screenshots

- Take a screenshot with Windows + Shift + S, open the destination folder in Gho and press Ctrl + V. Gho saves it as a timestamped PNG. Ctrl + Z undoes the paste.
- Gho tries PNG first, then the Windows bitmap formats if the PNG is unusable. Image conversion runs in the background.
- Copied files and attachments still take priority over a clipboard image. Pasting in a text field keeps editing text.

### Organizing files

- Select multiple items and press F2 to preview new names with numbering, dates, find and replace, prefixes, suffixes and case changes. File extensions stay intact.
- Smart Rename checks for conflicts with files hidden by the current filter and reuses that check as you edit.
- Add colored tags to files and folders, filter the current folder by tag and search within tagged files. Tag assignments stay out of exported settings.
- In Quick Look, select ZIP entries with Ctrl or Shift, then drag them out or choose Extract here. A single click returns to one item.
- The toolbar keeps the item count visible and puts extra hidden-file information in its tooltip.

### Transfers and previews

- Pause and resume supported transfers and see progress on the Windows taskbar.
- Gho offers Keep both, Skip and Replace for supported file conflicts. Windows handles cases that need additional choices.
- Updated file icons and added album artwork and more image thumbnails, including SVG. HEIC, AVIF, RAW and Photoshop previews depend on installed Windows codecs.

### Responsiveness

- Scrolling prioritizes visible thumbnails and briefly defers background folder scans during rapid navigation.
- Redrawing the same files reuses thumbnail requests while showing newly available images. Folders without tags skip per-item tag lookups.
- Large ZIP previews use fewer temporary allocations when sorting folders and files.

## 1.4.6 (2026-12-15)

### Sidebar and navigation

- Downloads now uses a circular arrow. On hover, the ring expands slightly as the arrow dips and settles back into place.
- The Settings gear turns 60 degrees while its center gently pulses. The Recycle Bin lid lifts and closes independently of the bin.
- Refresh completes a full turn in 450 milliseconds. Back, Forward, Up and New Tab use shorter movements for quick navigation.
- Updated the Desktop, Documents, Pictures, Music and Videos shortcuts with matching artwork and individual hover animations.

### File controls

- Added motion to Cut, Copy, Paste, Rename, Copy Path, Undo and Redo so each action is easier to recognize on hover.
- Refreshed the icons for search, filtering, sorting, preview and view modes. Grid, list and column controls now have distinct transitions.

### Rendering and performance

- Gho draws these animations in Rust using the existing GPUI renderer and SVG artwork. Each animation runs once per hover and stops when the pointer leaves.
- File rows keep static icons. Idle controls draw their regular artwork without requesting more animation frames.
- Added checks for icon rendering at different sizes, animation timing and hover cancellation.

## 1.4.5 (2026-12-15)

### Windows integration

- **Open folders in Gho** now comes first in Settings → Startup. Windows can launch Gho on demand, including for **Show in folder** in supported apps.
- Choose whether Gho stays open in the background independently. Closing the last window can now quit Gho without giving up folder integration.
- Win+E has its own switch under Startup → Sign-in, tray, windows and shortcuts. Turn off folder integration to restore the previous handler for your Windows account.

### Downloads by date

- Downloads now groups files and folders by modification date. Headings cover Today, Yesterday, Earlier this week, Last week, Earlier this month, Earlier this year and Older.
- Sort inside each group and filter the folder without losing the date headings. The same order carries across Details, Icons and Columns.
- Gho follows your Windows Downloads location, including redirected folders. You can turn grouping off from the view menu or Advanced settings → Sorting and view.
- The icon grid builds just the headings it needs, skipping the extra per-file layout used by Details. The groups refresh on the first redraw after midnight without an idle timer.

### Sidebar and settings

- Open Appearance → Sidebar and tabs to adjust shortcut icons from 16 to 36 px. The slider marks the 21 px default. Click the size to reset it.
- Adding a seventh shortcut keeps your chosen size. Extra shortcuts wrap and scroll. List and compact icons stay proportional.
- Hide the Workspaces button without losing your saved workspaces. You can still open Workspaces from the command palette.
- Fresh installations start at 100% interface scale. Existing scale preferences stay in place.
- Settings now separates everyday controls from less common options. The custom background image feature has been removed. Blur, transparency and tint are still available.

### Search, menus and notifications

- The search field has clearer focus and hover states. Clearing a query while typing keeps the cursor in the field for the next search.
- **More options** is easier to reach. Submenus open faster and allow more time to move diagonally into them, including near a screen edge.
- The delete confirmation travels a shorter distance and fades out sooner. Undo remains available for ten seconds.

## 1.4.4 (2026-12-14)

### Faster photo folders

- JPEG workers reuse the Windows imaging setup between photos. Each file still opens in a fresh decoder so rotation and image data stay separate.
- Resizing RGB images and transparent PNGs takes less work while preserving thumbnail dimensions, colors and transparency.
- Returning to previously viewed photos uses fewer memory copies when reading cached JPEG thumbnails.
- New thumbnails appear immediately and finish fading in over 55 ms. The grid shares one animation request across the visible photos and no longer draws a second icon behind each one.
- Search results reuse file paths when requesting thumbnails.

### Tabs and navigation

- New Home tabs skip an extra folder focus change. Tabs open at their final width so labels and close buttons stay in place during rapid clicks.
- Dragged tabs follow the pointer without replaying a slide on release.
- Expanding a sidebar branch uses one animation for the group, keeping folder names readable as they appear.
- Quick Look keeps tall portraits and wide panoramas in frame.

### Search and selection

- Suggestions get individual rows, full-name tooltips and up and down arrow navigation.
- Remove one recent search with its X or the Delete key. This leaves files and other recent searches alone.
- Clear filters directly from an empty results screen while keeping the filename you typed.
- Selecting one file can now show its size without scanning the entire folder. Hover over the size for exact bytes or the folder calculation status.

## 1.4.3 (2026-12-13)

### Photo folders and scrolling

- Gho now loads the next page of thumbnails in the direction you scroll. Recently viewed images stay in memory for the trip back.
- Large JPEG thumbnails use the original file buffer to read dimensions and camera orientation, avoiding an extra copy of the photo.
- Gho prepares thumbnail colors in the background and can display several ready images in a single update. The first image can appear as soon as it is ready.
- PCs with 16 or more logical processors can use up to eight thumbnail workers.
- The thumbnail cache frees space without copying every cached file path.

### Quick Look

- Audio previews show a waveform generated from the recording. Click or drag across it to jump to a specific moment.
- Waveforms are generated in the background and cached for repeat previews.
- Video previews have a draggable timeline, clearer playback progress and controls that adapt to the window width.
- Refined volume controls, timestamps and file details across audio and video previews.

### Settings and updates

- Less frequently used options are grouped into expandable sections. Settings search still helps you find individual controls.
- New installations check GitHub Releases weekly. Existing installations keep their update preferences.
- You can change the schedule, turn automatic checks off or check manually in **Settings → About → Updates**.

## 1.4.2 (2026-12-12)

### Photo folders and thumbnails

- Large JPEG photos can now load directly at thumbnail size using the built-in Windows JPEG decoder. Gho falls back to its existing Rust decoder for unsupported photos.
- Gho shrinks the image before converting its colors, so it spends less time processing pixels you never see.
- Returning to a photo folder takes less work. Gho prepares cached thumbnails for display more efficiently and updates the list of recently viewed images in one pass.
- Fixed a timing issue that could prevent a thumbnail from loading again after it left memory.
- Background workers stay asleep when all the thumbnails in view are ready.

### Quick Look

- Zoom in and out more smoothly when examining photos.
- Quick Look waits for a preview-quality image instead of briefly stretching a small grid thumbnail across the window.

### Files and folders

- Large selections from a single local SSD folder can now be checked in parallel before copying. Conflicts still go through Windows.
- Gho reuses the copy plan to show the total size instead of scanning the same files twice.
- When copying more than 12 items through the fast copy path, Gho asks Windows to refresh the destination folder once.
- Folder listings reuse Windows file information. Recycle Bin size calculations also use the faster folder scan where available.

### ZIP archives

- ZIP previews read names and sizes from the archive directory and skip decoding names beyond the preview limit.
- Extracting many small files takes fewer folder checks and uses smaller temporary buffers. Existing files remain protected against accidental replacement.
- Cancelling extraction also stops the initial ZIP scan.

## 1.4.1 (2026-12-12)

### Window and appearance

- Switch off background blur in **Settings → Appearance → Window frame** for a solid frame. Buttons, tabs and menus keep their Liquid Glass effects.
- Turn blur back on to restore your transparency, blur strength and frame tint. Gho remembers the values while the controls are hidden.
- Adjust the frame tint independently of transparency. A hint explains why the backdrop is hidden at 0% transparency.
- Each window manages its own backdrop and releases it when you turn the effect off.
- Appearance settings now group related controls together and show a live theme preview when there is room.

### Tabs and navigation

- Open multiple Home tabs without changing what earlier tabs show. A new Home tab no longer loads the previous folder behind it.
- Tabs adapt to the available space. Pinned tabs stay compact, split tabs get more room and the active tab eases into place.
- The search field can borrow space from the tab strip while you type, even in a narrow window.
- Address bar folders have more breathing room and a gentle highlight as you move between them.
- The sidebar uses softer section breaks and tighter indentation for nested folders.

### Search and file browsing

- Start typing a filename to see matching suggestions. Click a suggestion or use the keyboard to fill in the search field.
- Reuse recent searches from the current session. Recent terms stay in memory and follow your search history preference.
- The search box makes it easier to tell which scope is active.
- Filenames stand out more clearly from dates, sizes and other details.
- Refined selection feedback, icon size changes and scrolling between Settings sections.

## 1.4.0 (2026-12-11)

### Tabs and navigation

- Click **+** to open Home in a new tab immediately, even when Home is already open. The button now has a tooltip that explains where it goes.
- Keep your preferred **Ctrl+T** action. The keyboard shortcut can still open the folder picker, Home, or the current folder.
- Fixed a brief flash of generic yellow folders when opening a tab. Desktop, Downloads, Documents, Music, Pictures, and Videos keep their familiar icons while Windows refreshes the list.
- Opening a tab makes room for it gradually. Closing one lets neighboring tabs slide into the gap without leaving an invisible button behind.
- Pinning and unpinning animate the change in tab width. Dragging takes priority over the animation.
- Keyboard navigation brings an offscreen tab into view in a consistent amount of time, even across a long tab strip.
- Moving the pointer over address bar folders and separators now gives a soft highlight. The path stays readable without extra refraction.

### Photos and Quick Look

- Press **Space** on a photo to see a filmstrip along the bottom of Quick Look. Click a thumbnail to jump directly to that photo.
- The strip follows the current folder or search result order and skips unrelated files. Hover over a thumbnail to see its filename.
- The selected photo has an accent outline. The strip fits up to seven photos, reduces to five or three at smaller widths, and hides when space is tight.
- The main photo fits above the strip. File size and image dimensions remain in the footer.
- The strip reuses existing thumbnails and looks at a limited number of nearby entries. It honors thumbnail preferences and avoids downloading cloud placeholders.
- Newly decoded photo, video, and PDF thumbnails fade in over their file icons. Returning to a cached folder skips the animation.

### Selection toolbar

- Wide folder panes show one extra action based on the selection. The usual open, cut, copy, rename, and delete controls stay in place.
- Select a folder to open it in another tab, or select a supported photo, video, audio file, PDF, text file, or presentation to preview it.
- Select a supported archive to extract it into a new folder. Select multiple items to compress them into a ZIP.
- Other file types get a Properties shortcut. Split and narrow panes retain their compact controls.

### Appearance and sidebar

- **Dark** is the default for fresh installs. It uses a #464646 window frame and a darker file pane. **Dark gray** keeps its charcoal frame and dark file pane. Saved theme choices are preserved.
- Theme previews scale with the interface. A checkmark identifies the selected option alongside its accent outline.
- Settings now uses a gear icon. Settings and Recycle Bin respond to hover more quickly in both the expanded and collapsed sidebar.
- The sidebar highlight slides between nearby items. Distant selections settle at their destination instead of sweeping across the whole sidebar.
- Sidebar scrolling, resizing, and expanding folders reposition the highlight immediately.
- Home, favorites, and Settings categories no longer flash a solid background before their hover effect appears.

### Glass and responsiveness

- Glass controls have a thinner reflective edge, a clearer center, and a highlight that follows the pointer. Removed the colored fringe around the edges.
- Quick clicks get their own press feedback, even before the hover animation finishes. Moving away reverses the transition from its current position.
- The glass shader uses up to five background samples instead of seven. Smaller controls copy a smaller area of the background.
- Thumbnail lookups skip sizes that have never been loaded and avoid sorting an extra list for each cache miss.
- Inactive controls skip animation calculations. The new transitions respect the Windows animation setting.

## 1.3.0 (2026-12-07)

### Icons and previews

- Replaced the bundled folder and file artwork with the Gho Solid SVG icon set. The grid draws these icons larger within the existing tiles.
- Show a preview of a file inside folders in icon view. Gho prefers an image, then a PDF or another file-type icon. Empty folders keep the standard folder icon.
- Keep image and video thumbnails. Video thumbnails have perforated filmstrip edges.
- Use the registered icon when WinRAR, 7-Zip, or another app is the default for ZIP files. Gho’s built-in ZIP icon remains the fallback.
- Keep the full-size WinRAR artwork and trim the faint reflection underneath it.
- Load folder previews on a separate background queue and limit how many entries each folder preview inspects.

## 1.2.0 (2026-12-06)

### Navigation

- Redesigned the expanded sidebar with rounded groups for shortcuts, This PC, and Network. Removed the Favorites heading to give shortcuts more room.
- Right-click a pinned folder or Recycle Bin to move its label below or beside the icon. Gho remembers each item’s placement.
- Improved drive-name spacing and capacity-bar alignment. Expanding a folder near the bottom of the sidebar no longer dims the entire group.
- Redesigned the top tabs around a soft selected fill. Hover uses the same shape as selection, and the close X turns red on hover.
- Kept tab icons, labels, and control spacing steady when activating, pressing, or dragging tabs. The drag preview has a distinct lifted edge.
- Smoothed the sidebar slide and crossfade, tab reorder motion, folder disclosure, menu entrances, and toolbar hover transitions.

### Glass and search

- Integrated Liquid Glass directly into Gho’s Windows renderer. The effect uses background refraction, a curved bevel, color dispersion, and a reflective edge.
- Adapted Liquid Rust’s optical math for DirectX and included its MIT notice. Glass is built in and respects Windows animation preferences for transitions.
- Made search hover glass fade in and out, with a softer rounded edge and a single focus border while typing.
- Made the search options popover more compact. Scope buttons, Type, Size, Date modified, and file contents stay within reach. Keyboard guidance appears during keyboard navigation.
- Simplified the address bar with a solid surface, a subtle border, and consistent breadcrumb typography.
- Refined right-click menu surfaces, row alignment, and keyboard highlighting.

### Details and performance

- Made the primary sort arrow easier to spot in Details view and search results.
- Redesigned empty-folder and no-result states with more readable supporting text.
- Matched the entrance motion of file-operation toasts and the selection count while keeping the file list in place.
- Limited glass backdrop copies to the required sample area and skipped additional blur samples for very small blur radii.
- Skipped hover processing for clipped controls and used a lightweight fill for tab hover.
- Retained the existing GitHub Release updater and Windows installer and portable downloads.

## 1.1.0 (2026-12-04)

### Features

- Play supported video files in Quick Look with a draggable timeline, playback time, and pause and resume controls.

### Fixes

- Keep search open when switching between This PC and the current folder.
- Add more dark theme presets and a custom color picker with a saturation and brightness area, hue strip, and RGB and hex entry. Selecting a custom theme replaces the active preset.
- Improve Windows backdrop blur and tint controls. Move Blur color directly below Theme and give the standard Dark theme a #191919 background.
- Keep tabs in the top bar and keep saved Workspaces available there. Round the active tab into the file pane and keep the title, icon, and button spacing consistent when dragging. Use a quieter hover highlight and show full tab names when they are cut off.
- Make Inter Medium the default and refine spacing in the toolbar, Settings, search field, and address bar.
- Show the Home and Recycle Bin names once in their tabs, and use a neutral Home icon in the sidebar.
- Render folder and file SVG artwork close to its on-screen size for smoother edges at different Windows display scales.

## 1.0.0 (2026-11-25)

### Gho

- Give favorite shortcuts more room in narrow sidebars, and show drive names above their free-space indicators.
- Make the active tab easier to spot and show full tab names on hover.
- Streamline Settings navigation, improve search scrolling and narrow-window layouts, and offer a clear action when a search finds nothing.
- Bundle Allo Medium and SemiBold, plus Inter Regular, Medium, and SemiBold.
- Make wheel motion settle sooner, shorten panel transitions, and improve empty states and Quick Look shortcut hints.
- Prioritize visible folder sizes and batch ready results so the file list redraws less often.
- Avoid duplicate icon requests for files that share an icon.

## 0.8.18 (2026-11-25)

### Gho

- Use the teal Gho folder logo for the small Windows taskbar icon.
- Expand recent release notes to cover the features and performance changes shipped since 0.8.15.

## 0.8.17 (2026-11-25)

### Gho

- Keep the bzip2 dependency's license notice in Windows builds.
- Speed up future Windows installer builds by reusing compiled Rust dependencies and using a verified prebuilt license tool.

## 0.8.16 (2026-11-25)

### Gho

- Add Settings search, a compact two-row header, and refreshed Gho file icons.
- Play audio directly in Quick Look and show supported media and document previews.
- Speed up SSD copies, folder size calculations, search, and Windows context menus.
- Add password prompts for encrypted ZIP and 7z archives.
- Choose Desktop as the startup location and see delete notifications in the bottom center.
- Scroll continuously through PDF pages in Quick Look, including while zoomed in.
- Browse neighboring files with translucent arrows and see file size and image dimensions in the preview footer.

## 0.8.15 (2026-11-21)

### Gho

- Keep the sidebar collapsed until you click the toggle or press Ctrl+B.
- Show top-bar search results at your chosen icon size, with thumbnails where supported.
- Simplify update checks to one Gho GitHub Releases request and keep version comparison on your PC.

## 0.8.14 (2026-11-21)

### Gho

- Drag items under This PC to reorder them. An insertion line shows where they will land.
- Adjust background blur with a percentage slider and read the sidebar more easily in light mode.
- Choose daily or weekly update checks, turn them off, or check manually.
- Remove saved settings by default when uninstalling and use English throughout setup.

## 0.8.13 (2026-11-21)

### Gho

- Make the Gho interface and release notes English-only; remove Chinese translations and language selection.
- Require SHA-256 checksum verification for all downloaded in-app updates.
- Remove unused Arke icons and outdated development files.
- Expand protection against accidentally committing local credentials and private files.

## 0.8.12 (2026-11-21)

### Gho

- Extend smooth wheel scrolling to the sidebar and other scrollable pages.
- Use new appearance and layout defaults for fresh installs.
- Add a GitHub button in Settings and use the Gho repository for release checks.
- Let the selection badge slide up in the bottom-right corner while keeping the file list at the same height.
- Make the filename caret blink in Properties.
- Show supported image and video thumbnails in the Recycle Bin's Large icons view.

## 0.8.11 (2026-11-21)

### Gho

- Use frame-paced mouse-wheel scrolling in folders, search results and the Recycle Bin.

## 0.8.10 (2026-11-21)

### Gho

- Synchronize Settings wheel scrolling with the window's frames and skip painting offscreen settings.
- Add native blur behind the transparent outer frame.

## 0.8.9 (2026-11-21)

### Gho

- Give search fields a thicker, rounded blinking caret.
- Keep background transparency in the outer frame and ease mouse-wheel scrolling in Settings.
- Change interface scale with Ctrl+Plus and Ctrl+Minus and show the new percentage briefly.
- Place tabs at the top by default.

## 0.8.8 (2026-11-21)

### Gho

- Show a blinking caret in the top search field.
- Spread icon columns across the pane with small, equal side margins and keep partial rows aligned.
- Give Settings sections larger headings and replace Mica with adjustable background transparency. New and upgraded profiles start solid until transparency is set.
- Round the bottom corners of a top tab preview when it leaves the strip.

## 0.8.7 (2026-11-21)

### Gho

- Make Settings a continuous page with section links that follow scrolling.
- Add blinking search carets and a scrollable Windows font list.
- Add a Large icons layout to the Recycle Bin.

## 0.8.6 (2026-11-20)

### Gho

- Add a setting to hide Network from the sidebar.
- Use a shadcn-inspired font search field and share the icon slider size across folders.
- Match the connected tabs and the selection footer to their surrounding surfaces.
- Keep thumbnail and search caches in memory.
- Show modification times in 12-hour format next to the date.

## 0.8.5 (2026-11-20)

### Gho

- Give archive zipper icons teal teeth and a blue pull.
- Calculate folder sizes with two background workers and show modification dates as MM/DD/YYYY.
- Add a bottom-right selection summary option and join the active top tab to the file pane.
- Add a searchable font picker that keeps the Windows fonts you choose.

## 0.8.4 (2026-11-20)

### Gho

- Hide the Shelf in both sidebar layouts and remove its menu and keyboard commands. Existing shelf references stay on disk.

## 0.8.3 (2026-11-20)

### Gho

- Redraw the ZIP and archive icon with zipper teeth and a pull tab.

## 0.8.2 (2026-11-20)

### Gho

- Give PDFs a red label and audio files a play badge in the file list and icon grid.

## 0.8.1 (2026-11-20)

### Gho

- Bundle Allo and use it as the default interface font.

## 0.8.0 (2026-11-20)

### Gho

- Rebranded the Arke 0.7.3 interface and installer as Gho.
- Removed the upstream release automation and kept diagnostics local. Update checks start off and require a Gho release feed.

## 0.7.3 (2026-11-20)

### Fixes

- Network folders on a computer whose name isn't in English letters (Chinese, for example) open again instead of reporting "Can't find a server" and retrying. A server whose name Arke can't look up itself is no longer called unreachable before Windows has tried it. (#262)
- With folders expanded in the list, dropping onto a file inside an expanded folder puts the items in that folder, not in the folder above it. (#260)
- Two-finger scrolling on a touchpad works right away over an Arke window you haven't clicked, instead of only after a click. (#258)

## 0.7.2 (2026-11-20)

### Fixes

- When a network server can't be reached, the message no longer gets cut off: it now gives only the reason, which already names the server.
- Show settings file (Settings › About), and saving a problem report as a file, now show the file in Arke instead of File Explorer.
- Open with… works on Windows 10 again: it showed "No program is associated with the type of file" instead of the list of apps (#239).
- The log no longer fills with harmless errors each time a menu or the Properties window closes, so problem reports show the errors that matter.
- While a folder is loading, the bar below the path no longer shows the item count of the folder you came from.
- Tooltips no longer start under the tip of the mouse pointer, where the arrow covered part of them; they show below it like in File Explorer. The sidebar button's tooltip sits under the button like Back's and Forward's. (#246)
- Opening a network location Windows already knows is unreachable now says so with Retry, and opens it once the server is back, instead of showing an error number.

## 0.7.1 (2026-11-19)

### Fixes

- Dropdowns in Settings open right under their button again, as wide as it, instead of a button's height lower, and open on the right monitor when the button sits across two monitors. A search filter's menu lines up with its button, and clicking anywhere on that button closes it. The › folder menus in the address bar open under the bar, or above it near the bottom of the screen. Menus and dropdowns opened with the mouse only highlight the option under the pointer; the arrow keys still start from the current one.
- A file could get stuck to the pointer after opening it, when the program it opened in took the mouse button's release, and every click afterwards moved it. A drag now ends as soon as the button is no longer down, and Esc always cancels it.
- Pasting files copied in a Remote Desktop session, an Outlook attachment or a file inside a zip folder now works instead of saying the clipboard has no files. (#221)
- The preview pane now scrolls sideways for wide spreadsheets and CSV or TSV files, with Shift+wheel, a sideways swipe or a scrollbar along the bottom, while the normal wheel still scrolls up and down.
- Files whose type has its own icon, such as AutoHotkey scripts, no longer show up with a tiny dot instead of the icon.
- The release notes shown before updating now use the interface language, as What's new does after the update.

## 0.7.0 (2026-11-19)

### Features

- "Show more options" on a folder's empty space now lists "Give access to" with its items, as File Explorer does, and no longer waits about 1.5 seconds for it. Windows submenus that fill only when opened are kept and filled when you open them. (#129)
- Files dragged in from programs that don't keep them on disk, such as Outlook attachments and messages, images from a browser, or files inside a zip folder, are now saved into the folder they are dropped on, with progress and Cancel in the operation center. (#206)
- Network shares in This PC search are much faster to index and to search: folders are listed several at once in large batches, a daily rewalk lists again only the folders that may have changed, and searching names or file contents below an indexed share takes the files from the index instead of walking the share. Results show up while the first walk is still running. A NAS's snapshots are skipped wherever they show up, and a share opened both as a mapped drive and as `\\server\share` is indexed once.
- Emptying the Recycle Bin and deleting items from it permanently now run as Arke's own operation, with no Windows dialogs: progress and Cancel in a toast and the operation center, and items that can't be deleted are named while the rest still go. Items Windows reported as "Item Not Found" (names ending in a period, data already gone) are now removed.
- A pinned tab keeps its folder: opening another folder from it (a subfolder, the address bar, the sidebar) opens a new tab next to it instead, and Back from that tab returns to the pinned one
- Opening a folder in a new tab switches to the tab already showing it instead of opening a second one; "One tab per folder" in Settings turns this off, and Duplicate tab still makes a copy
- A tab's right-click menu can pin its folder to the sidebar, or unpin it when it's already there
- A setting for what Ctrl+T does: the Go to folder box, a new tab with Home, or a new tab on the current folder (#90)
- Right-click the Back or Forward button to list the folders behind or ahead, and pick one to go there in a single step (#152)
- Mapped network drives, recent network places and saved remote locations can be renamed: right-click one in the sidebar or on Home and choose Rename (or press F2 while it is open). The name is kept in Arke only, so Windows' own drive label is never changed, and it shows in the sidebar, Home, the path bar, tab and window titles and the search scope. Leave the name empty to get the default one back.
- Text boxes now have a right-click menu with Undo, Cut, Copy, Paste, Delete and Select all, in the rename box and while editing the address. Ctrl+Z undoes typing in a text box.
- Single window mode, on by default: folders from other apps, Win+E and starting Arke again open as a tab in the window you used last ("Open in new window" still opens one). Last tabs now remembers every open window, not only the last one closed, and brings them all back.
- The path bar now fills the title row up to the search box: click its empty part to type a path, drag it to move the window, or double-click it to maximize. The search box grows with long text instead of cutting it off, and with the preview pane open, the gap before it lines up with the preview's divider. (#120)
- Updates now download quietly in the background and install the next time Arke restarts: when you quit it, when Windows restarts, or after half an hour in the background with no window open. Instead of a pop-up, the Settings entry in the sidebar shows "Restart to update"; nothing installs while files are being copied, and nothing downloads on a metered connection.
- Add an interface scale (80% to 150%) in Settings under Appearance, and let you resize the sidebar by dragging its right edge (double-click the edge to reset). (#204)
- Ctrl+Shift+P opens a command palette: search any Arke command by name, see its shortcut, and press Enter to run it (typing > in the Ctrl+T box does the same). Settings has a new Keyboard shortcuts page where you can record your own key for a command, swap it with a command that already uses it, and reset one or all.
- Menus now open in windows of their own, like Windows menus: context menus and their submenus, the tab, sidebar and history menus, the edit menu of text boxes, the address bar's folder menu, the Recycle Bin menu and the dropdowns in Settings. Near the edge of the window they are no longer squeezed and can reach past it up to the edge of the screen, and a submenu that doesn't fit on the right opens left of its own menu instead of jumping past all open menus.
- Properties is now Arke's own wide window (Alt+Enter, or Properties in the menus): a picture or icon with quick actions on top, and two columns of cards for the general facts, times, attributes and security (unblock, SHA-256 on demand), and for folders, drives and several items a bar showing where the space goes. Narrow windows fall back to one column. Everything applies at once, and a button opens Windows' own Properties for the rest.
- Drag a tab out of the tab list or the tab bar to open it in a new window where you drop it, with its split view and back/forward history; drop it on another Arke window to move it there. This works with single window mode on too.
- Drag files and folders onto a tab, in the sidebar or the tab bar: the tab comes forward after a short hover, and dropping on it moves or copies them into its folder, with the same keys and drop label as dropping on a folder. (#32)
- Folders now go in the sidebar's favorites: "Add to favorites" in a folder's or a tab's right-click menu (the tiles first, then the list below), or drag a tab, or a folder from Arke or File Explorer, onto the tiles or the list, where a mark shows where it goes. The list below the tiles is now called Favorites, and "Pin" is only for tabs.
- New top bar: the search box sits centered in the title row and searches the active pane, and each pane has its own row with Up, its path bar, its filter and its view buttons. Split view keeps a separate filter per side, shown on that side as a solid chip, and in a narrow pane the selection's buttons fold into a "⋯" menu. With tabs on top, the title row stays on top and the tabs go under it, as in VS Code. (#216)

### Fixes

- The active split pane is marked by a thin accent outline instead of a tint, the pane row no longer repeats the filter query, and a narrow search box shows a short placeholder.
- Sorting by Type now follows the type name shown in the column, as in File Explorer, instead of the extension. Types Arke has no name for show the name Windows has for them (such as "AutoCAD Drawing"). Files whose registered icon is the file itself now show it.
- While a video's preview frame loads, the preview pane and Quick Look now show the same pulsing picture placeholder as images, instead of text-like bars.
- The window title now follows the active tab: switching back to a tab no longer leaves the other tab's folder name in the title and taskbar.
- Sorting by size no longer keeps reordering the list while folder sizes are being worked out: rows stay put and the list reorders once, when every size is known.
- Settings no longer go back to the defaults when the settings file is read slowly (such as `%APPDATA%` on a network drive) and a folder was opened meanwhile. Windows on a second screen reopen there instead of on the main screen.
- Opening a saved workspace no longer opens a second copy of a pinned tab when the folder is spelled differently (another letter case or a trailing backslash).
- The "Open folders in Arke" setting now says that it also makes "Show in folder" in other programs (browsers, editors) open Arke. (#215)
- Text boxes now work by word with Ctrl: Ctrl+Left/Right moves, Ctrl+Shift+Left/Right selects, Ctrl+Backspace/Delete erases, and Shift+Home/End selects to either end. In a path each folder name is a word. (#219)
- The outline of the current folder's tile in the sidebar is no longer cut off at the edge. (#220)
- Extracting an archive that breaks off partway no longer leaves a damaged copy of the file it stopped in. On Windows 10 this happened with RAR archives that Windows' own reader can't fully decode; Arke now says so instead. Cancelling an extraction also removes the file it was writing. (#229)
- In Settings › Appearance, interface scale and list density are now two named rows of their card instead of two unnamed dropdowns side by side. (#230)
- With tabs on top, tabs that don't all fit now scroll sideways (with the mouse wheel too) and the active tab is scrolled into view, instead of the last ones being cut off and out of reach.

## 0.6.2 (2026-11-18)

### Fixes

- Files of types Arke has no icon of its own for, such as CAD drawings (.dwg), show the icon of the program registered for them, as in File Explorer, also on network shares
- Mapped network drives are named like File Explorer, "share (\\server)" or your own label, instead of all being "Network Drive".
- Changed the file operations button icon to a history icon so it no longer looks like a pending checkmark
- Open with… now opens the same Choose another app dialog as File Explorer, so you can pick Always to keep using that app for the file type
- A folder name too long for the address bar is cut off with an ellipsis instead of running over the title bar next to it
- Files dragged from one folder to chat apps such as WeChat carry the same shell data as a drag from File Explorer: the folder and its items, instead of full paths under the desktop
- Settings now offers "Space opens QuickLook" whenever QuickLook is running, portable and Microsoft Store copies included, and finds QuickLook installed in a folder chosen during setup
- Dragging a file out of an Arke window that is behind another program no longer brings Arke to the front, so a maximized Arke doesn't cover the chat window the file is dropped in; as in File Explorer, Arke comes forward when you click in it
- Pictures opened from Arke in the Photos app can go to the previous and next picture of the folder with the arrows, in Arke's sort order, as when opened from File Explorer

## 0.6.1 (2026-11-18)

### Fixes

- A command pinned to the top of the context menu from "Show more options" now shows right away instead of waiting for every extension in the Windows menu: its extension is read on its own. The first menu after pinning learns which extension that is. How long each extension takes is written to the log, to find a slow one. (#129)
- The background process that reads the Windows context menu is replaced after 100 menus, so threads that some Windows extensions leave behind on every menu (Work Folders) no longer pile up while Arke runs for days.
- Mapped network drives that Windows hadn't reconnected after a restart open again, like in File Explorer
- With New windows open to set to Last tabs, a window opened while Arke is already open starts on Home instead of the user folder (#178)
- Building the search index takes less memory at its peak, and memory held for changes is given back once they're folded into the index
- Checking for updates works where many people share one address (school, office, café): when GitHub's limit for its API is used up, Arke reads the releases page's feed instead (#183)
- Commands that apps add only to the menu of a folder's empty space, such as Everything's "Search Everything...", run again instead of saying no app is associated (#184)

## 0.6.0 (2026-11-17)

### Features

- The sidebar collapses to a narrow column of icons with Ctrl+B or the button at its top: Home, quick access, the pinned folders, the Recycle Bin and the Shelf, the drives (as C:, D:...), back and forward, the vertical tabs and Settings stay one click away, with their names on hover. Resting the pointer on the column opens the full sidebar over the content until you move away; right click the column to turn that off. Arke remembers which way you left it. (#91) (#122)
- Click the name of the selected item once more (not a double-click) to rename it, like File Explorer. (#89)
- Videos show a frame as their thumbnail in the icon views, the same picture File Explorer shows (from Windows, so formats work as they do there). It is made in a separate background process, so a damaged video or a misbehaving codec can't slow down or crash Arke. (#36)
- Thumbnails are kept small and compressed in memory and on disk, so a folder of pictures you've seen before fills at once, even after restarting Arke, and scrolling back never blinks. Big folders use far less memory: scrolling through 3,000 pictures now takes about half of what it did. Settings › Files and folders shows the cache's size next to Show thumbnails, with a button to clear it. (#95)
- The preview pane shows a file's name, type and dates in full, wrapping them in a narrow pane instead of cutting them off, and also lists its size and creation date. In Quick Look (Space), a name too long for the title bar shows in full on hover.
- In Quick Look (Space), Ctrl+wheel (or Ctrl+= and Ctrl+-, Ctrl+0 for 100%) makes text, Markdown, Word documents, sheets, slides, archive and folder listings and PDF pages larger or smaller; the zoom stays while you move between items. On a PDF or presentation the wheel turns the pages, scrolling a zoomed-in page to its end first. Images still zoom with the wheel.
- With QuickLook installed, Settings offers "Space opens QuickLook" next to the preview pane switch: Space then previews the item in QuickLook instead of Arke's quick look, and Space again closes it.
- Columns view columns can be resized: drag the divider on a column's right edge, or double-click it to fit the column to its longest name. The widths are remembered for every folder, and names cut off by a narrow column show in full on hover
- The preview pane scrolls through every page of a PDF and lists every slide of a PowerPoint file, not just the first
- In a split tab, the context menu of files and folders has "Copy to other pane" (Alt+C) and "Move to other pane" (Alt+M).

### Fixes

- The report text in Report a problem scrolls with the mouse wheel before the page does, and shows a scrollbar
- Details columns fit beside the preview pane again: the Name column narrows to make room for the other columns, so the last column is no longer cut off at the preview pane's edge
- Dragging files onto a window that sits on top of Arke, such as a launcher toolbar or an always-on-top window, now drops them there instead of moving them into the folder underneath in Arke. (#128)
- Searching a network location no longer walks a NAS's snapshot, recycle bin and thumbnail folders (such as Synology's `#snapshot`, `#recycle` and `@eaDir`), and stops at 2 million items. On a share with snapshots, indexing could run for hours, keeping a CPU core busy and Arke's memory growing.
- Arke stays quiet while nothing changes: an idle, minimized or tray-only Arke no longer redraws on every display refresh (it used to wake up more than a thousand times a second). With no window open it also frees its thumbnail memory and runs at background priority, and the progress ring of file operations costs less to draw.
- Sending thousands of loose files to the Recycle Bin at once is much faster, and Cancel now stops it.
- Rebuilding the search index also waits while Windows Energy Saver is on, including when plugged in, and follows it turning on and off.
- Thumbnails of large photos use far less memory: JPEGs are decoded at a reduced size, and big images are decoded one at a time.
- The helper process behind More options no longer wakes up 33 times a second while idle.
- Searching this PC no longer indexes a subst drive, or a second letter for the same drive, a second time.
- When many files change, the search index folds the changes in instead of reading the whole drive again, which on a busy drive used to take tens of seconds about every hour. The log now says why each full rebuild happens.
- The search index saves its progress less often, cutting its disk writes on busy drives to about a quarter.
- The background index service waits for changes instead of checking every 300 ms, and runs in efficiency mode with low memory priority.
- Typing in this PC search no longer starts a thread per CPU core for every keystroke, and a query that was typed over stops instead of running to the end.
- Folders that get thousands of new files at once, such as an extracted archive, now show them instead of keeping the old list
- Folder sizes use far less CPU: only folders on screen are measured, recent results are reused when you go back or into a subfolder, and at most two folders are measured at once
- Open tabs no longer wake up 20 times a second each to watch their folder
- Large folders take many changes at once without listing the whole folder again
- Settings › Search no longer has the change journal size: Windows can make a drive's journal larger but never smaller again, and Arke doesn't need a larger one. If you made one larger, docs/change-journal.md explains how to go back. (#150)
- In Settings › Search, the mouse wheel now scrolls the page while the pointer is over the dimmed sections shown when whole-PC search is off.
- Search no longer finds files from a folder that was deleted and made again, or replaced by another folder of the same name (as build tools and app updaters do).
- Search no longer misses changes when its folder watch overflows soon after a rebuild, or when the search service loses its place while the index is being updated: the rebuild now follows instead of being skipped. When the change journal keeps getting deleted (some cleanup tools do this), rebuilds are spaced further apart.
- When the search service was installed by an earlier version of Arke, Settings › Search offers to update it: Arke updates don't replace the service's own copy, so it kept running the old version.
- In a short window, the preview pane gives the preview less height so the file's name and details below it stay inside the window instead of being cut off at the bottom.
- Going back up to a folder sorted by size keeps the folder you came from in its place while its size is computed again, instead of moving it to the end. (#161)
- Updating the search service from Settings no longer fails with "file in use" while the service is running.
- The sidebar slides when it collapses or expands with Ctrl+B, and a row cut off at the bottom of the sidebar's places or tabs is dimmed so it reads as more below.
- Polish for the new 0.6 features: the sidebar opened over the content slides in and fades out, and stays open when the pointer comes straight back; a flick into the top-right corner of a maximized window lights Close up; videos show a frame in the preview pane and Quick Look; in a short window a PDF's pages fit the preview and its details get a scrollbar; PDF pages still rendering pulse; the column view's parent column no longer squeezes the current one out in a smaller window; and the "more items" line follows Quick Look's zoom.
- Moving items to the Recycle Bin no longer shows more items processed than were selected. When a folder had a file in use or Windows asked about deleting it permanently, the count could go past the selection.
- Opening many vertical tabs no longer squeezes the sidebar's places (This PC, Network): the tab list gives way first, down to three tabs, and scrolls. Only when the window is too short for that do the places shrink too.
- Collapsing and expanding the sidebar crossfades between the full sidebar and the column of icons while it slides, instead of switching from one to the other at the end.
- Floppy disk drives (A:, and USB floppy drives) are listed under This PC and on Home like File Explorer does, with or without a disk in them, and are never read just to show the list. Removable drives left out for having no disk are now noted in the log. (#125)
- Files dragged in from 7-Zip, NanaZip and other archive managers arrive: Arke asks the source for them again when they are dropped, which is when such an app extracts them, and takes them before it deletes its temp copies. (#168)
- An archive's preview lists each folder right before its contents, folders before files and names in order, like File Explorer; folders an archive only names in paths are listed too.
- When the window is maximized, the top-right corner of the screen and the top edge above the window buttons now hit those buttons, so flicking the mouse into the corner and clicking closes Arke, as in other Windows apps.
- Context menus and submenus open faster: a short fade in place instead of sliding in.

## 0.5.2 (2026-11-16)

### Fixes

- Uses much less memory on integrated graphics: a maximized window no longer keeps about 70 MB of drawing buffers it rarely needs.
- This PC lists cloud folders the way File Explorer's navigation pane does: a provider that registers a sync root for every synced folder (like Nutstore) shows only the folder it pins there. (#93)
- Closing Settings, Home or another page that opened in its own tab goes back to the tab it was opened from, not to the tab next to it.
- A filter menu in the search panel (Type, Size, Date modified) now closes when you click anywhere outside it, including blank space in the panel.
- Files dragged out of Arke now carry the same item list as File Explorer's drags, so apps that read only that (such as shortcuts on launcher toolbars) receive them. (#109)
- A context menu or submenu (such as More options) taller than the window is no longer cut off: it stays inside the window and scrolls, and the arrow keys scroll to the highlighted item. (#114)
- Report a problem opens GitHub's bug form with your version, Windows build, settings and the latest log lines already in it, so there's nothing to paste. A new Show log file button opens the log itself.
- Arke now always opens where Settings › Startup says (Home, last location or last tabs). Started with no folder, it could stay on the user folder when its settings were read faster or slower than usual. (#116)

## 0.5.1 (2026-11-16)

### Fixes

- Ctrl+W on the last tab closes the window, like File Explorer, instead of showing Home first. A window closed on Home opens on Home again when its tabs are restored. (#98)
- After Arke updates itself, it reopens with the tabs you had open.
- On Home, Settings, the Recycle Bin and What's new, Ctrl+K, Ctrl+F, Ctrl+Shift+F, Ctrl+L, Alt+Up and Alt+Left/Right work: the page steps aside (a tab opened just for it closes) and the key acts on the folder. (#77)
- Pressing Enter on a folder in the search results opens it with the cursor in the list, instead of leaving the search box focused with its options open. (#76)
- A long file name no longer makes the context menu very wide: Compress to and Extract to shorten it in the middle and keep the extension. (#87)
- The search options panel is tidier: everything lines up on one edge, the scope and filter sections are spaced apart, and Search file contents is lighter, clearly off when it can't be used.
- With Home or Settings open, the sidebar no longer also marks the folder under it as the current location, and clicking that folder in the sidebar now opens it. (#98)

## 0.5.0 (2026-11-15)

### Features

- Markdown previews now look like a README on GitHub: bold, italic, code and links (Ctrl+click to open), headings, nested and task lists, quotes, tables and highlighted code blocks. In Quick Look, Markdown and Word documents sit on a page. The preview pane shows the item's type and size under its name, buttons to open it, choose the app, copy its path and see its properties, and the rest of its details below, each with an icon; long locations wrap. Tooltips are lighter.
- The dark theme is calmer: a near-black background and softer text, also with Mica on. Selected rows stand out the same with every accent color.
- Swipe left or right with two fingers on a precision touchpad to go back and forward, like in a browser. A mouse wheel tilted sideways doesn't, and Settings › Files and folders can turn it off. (#70)
- Settings › Appearance › Theme has Dark gray, the dark theme of Arke 0.4, next to the new near-black Dark.

### Fixes

- Clicking inside the rename box now moves the caret instead of ending the rename, and double-clicking there no longer opens the file. (#69)
- Text and CSV previews no longer come up empty when the file breaks lines with a lone CR (like old Mac Excel exports), or has form feeds, vertical tabs or NEL characters in it. Those now start a new line.
- Declining Windows' approval prompt while updating an Arke installed for all users no longer closes Arke. It stays open, the update notice says the update didn't happen and offers Try again, and Settings › About shows "Not updated".
- Win+E now opens Arke the same way starting it does, following "New windows open to" (your last tabs when it is set to them), instead of always opening Home. (#73)
- Fixed a rare crash: if the text in a box changed while you were selecting in it with the mouse (for example Tab completing the path bar during a drag), the next key you pressed could close Arke.
- Markdown previews no longer come up empty for files saved with lone CR line breaks, and a paragraph with form feeds in it no longer disappears.
- Search across the PC lists files added since indexing in a fixed order when they match equally well, so the same results stay on top.
- In a short window, the vertical tab list no longer disappears below the places in the sidebar: both parts scroll on their own and at least three tabs stay in view.
- Back from a folder opened from Home now returns to Home, like a browser, and back on Home shows the folder it was opened from. (#70)
- Removing one copy of Arke while another is installed or running (say a portable copy next to an installed one) now removes only that copy. The search service, settings, saved passwords, index and the other copy's folder handling stay, and the other copy keeps running.

## 0.4.0 (2026-11-14)

### Features

- After an update, Arke opens a What's new tab once, in your language, and Settings › About shows it again; a found update gets a notice with its notes and Download, the tray menu offers it, and Arke checks again every hour while it keeps running
- Ctrl+K searches the whole computer, like Ctrl+F for this folder and Ctrl+Shift+F for its subfolders
- Arke now has an installer: arke-<version>-setup.exe installs it for your account without administrator approval (or for all users), adds it to the Start menu and Settings › Apps, and updates through the installer. (#56)

### Fixes

- Report a problem also says who handles folders and Win+E right now (Arke, File Explorer or another program), to find out why Win+E opens File Explorer on some PCs (#34)
- The first-run card stays in the bottom right corner instead of covering the sidebar when animations are on
- Switching the update channel in Settings now checks that channel right away, instead of showing the old channel's result until the next check.
- Win+E opens Arke again on PCs where Windows now sends it straight to File Explorer: while Arke runs in the background it takes Win+E with a keyboard hook that only reacts to E with a Windows key held. (#34)
- Quitting Arke no longer leaves its context menu helper running for another 20 seconds, and arke --quit now waits until Arke has exited.
- When antivirus software stops the new version from starting after an update, Arke now puts the previous version back and says so, instead of leaving an exe that can't start.
- Building on Linux or macOS now stops right away with a clear "Windows only for now" message instead of a proc-macro error. (#57)

## 0.3.0 (2026-11-13)

### Features

- Back and forward cross tabs in the order you went: once a tab is back at its first folder, back returns to the tab you came from; a setting keeps them within the current tab
- Fast Recycle Bin: on local drives a folder goes to the Recycle Bin at once (20,000 files in about 0.25 s instead of 40 s) and restores as usual; anything else is left to Windows, and it can be turned off in settings

### Fixes

- Mouse back and forward buttons work anywhere in the window, not only over the file list
- Going up or back selects the folder you came from also when its name differs in case or you go back more than one level
- Renaming in the icon views shows the name again instead of an empty sliver

## 0.2.0 (2026-11-13)

### Features

- Folders opened from other apps open as a tab in the window you used last, with a setting to keep opening new windows
- Win+E and the File Explorer icon keep opening File Explorer unless you turn on the new "Win+E and the File Explorer icon open Arke too"

### Fixes

- Long text in a text box scrolls to keep the caret in view instead of running past the edge
- File Explorer started from the taskbar or Start is no longer moved to Arke by "Open folders in Arke"
- "Show in folder" from Edge, Chrome and VS Code selects the item instead of hanging for 20 seconds, also in a folder that is already open
- Clicking the notification area icon brings back the open window instead of opening another one
- Closing the last tab leaves the window on Home; closing Home then closes the window
- Turning off "Open folders in Arke" fully undoes the registration of a release exe (arke-<version>.exe); before, its values were left behind as another program's

## 0.1.1 (2026-11-12)

### Fixes

- Changing the NTFS change journal size no longer fails with exit 1
- Release exes come with a build provenance attestation: check one with `gh attestation verify`

## 0.1.0

First public release.

- **Never freezes.** Listing, sorting, thumbnails, folder sizes, search and file operations run
  off the UI thread, so slow network shares and folders with 100,000 files stay smooth.
- **Search everything as you type**: this folder, its subfolders or the whole computer, from an
  NTFS index built in seconds (optional background service), with type, size and date filters
  and search inside files, including PDF and Office documents.
- **Many folders at once**: vertical tabs you can pin and save as workspaces, split view with
  synchronized browsing and folder compare, spring-loaded folders and a shelf.
- **Views and previews**: details (with folders that expand in place), icons at any size and
  columns; a resizable preview pane and Quick Look for images, PDF, Word, Excel, PowerPoint,
  code, Markdown and archives.
- **Files**: Windows' own copy engine with undo and redo, a per-drive queue, batch rename and
  archives (zip, 7z, tar, RAR). A delete that fails names the file and the program holding it,
  with Retry, and the rest of the selection still goes.
- **Places**: network shares that fail fast, OneDrive and other cloud folders with sync status.
- **Clean to remove**: an optional Start menu shortcut, and Settings › About › Remove Arke from
  this PC (or `arke --uninstall`) takes away the search service, shortcuts, saved passwords, the
  jump list, Arke's data and the exe.
- **Report a problem** hides your account, profile folder, computer and server names (and by
  default file names), and shows the exact text before it is copied or saved.
- Light and dark themes, accent colors, screen reader support, English, Simplified and
  Traditional Chinese, x64 and ARM64. No telemetry, one exe, and apart from the optional search
  service no registry writes unless you turn on "Open folders in Arke".

Experimental in this release (tested with automated tests and local test servers, not yet widely
in real use; feedback in issues is welcome):

- Opening folders in Arke instead of File Explorer (Settings › Startup)
- SFTP and WebDAV locations
- "Syncing" and "not synced" cloud badges
- Handing copies and moves to TeraCopy
- Releasing a drive when another app ejects it
- The ARM64 build (cross-compiled, not yet tested on real ARM hardware)
