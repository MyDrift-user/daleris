# Icons in the right-click menu

Some programs put entries into the right-click menu without icons. For those of **7-Zip** Daleris brings its own, in the style of the rest of the menu: dark lines with one part in the accent colour, light and dark. They're there without doing anything.

![7-Zip's menu in Daleris, with an icon for every entry](../assets/screenshots/7zip-icons.webp)

An icon the program brings itself, such as with *Icons in context menu* in 7-Zip's options, goes before Daleris's.

## Another icon for an entry

1. Right-click something that has the entry in its menu once, a ZIP file for 7-Zip, then open **Settings > Right-click menu > What you right-clicked last**.
2. Point at the entry and click the palette. What's in a submenu shows with a click on it.
3. Take one of Daleris's, an **SVG file…**, or **Paste SVG** and **Use**. **Automatic icon** brings back the one from before.

That works for every entry of every program, and for commands of your own. Administrators can set icons for everybody with the [policy](../PolicyDefinitions/README.txt) `ContextMenuIcons`.

## For other archivers and programs

The icons below aren't tied to 7-Zip. Copy one with the button in its corner and paste it as above, for "Extract here" of another archiver, for example.

Your own can be any SVG of up to 16 KB. To match the others:

- `viewBox="0 0 16 16"`, lines 1 wide with round ends
- `#000` becomes the colour of the text, `#00f` the accent colour, and `#0f0` what lies on the accent colour
- shapes only: text, pictures and scripts are left out

**Copy prompt** beside the icons copies a text that asks an AI for one like these.

## Adding icons to Daleris

Drew some for another program? Pull requests are welcome. They're in [`assets/icons/programs.svgs`](../assets/icons/programs.svgs), a line each: what they're for, a tab, and the SVG on one line.

```text
v:sevenzipcompress	<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">…</svg>
```

An entry goes by its verb, `v:` and the verb, which is the same in every language, or by its text, `l:` and the text without what belongs to one file. All in small letters, and several with `|` between them. To see what an entry is called, give it an icon in Settings: its name is then in a `micon=` line of the [settings file](install.md#settings-file-and-logs).

They're under the same licence as Daleris.

# The icons for 7-Zip

## 7-Zip

The entry itself.

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M3 1.5h10A1.5 1.5 0 0 1 14.5 3v10a1.5 1.5 0 0 1-1.5 1.5H3A1.5 1.5 0 0 1 1.5 13V3A1.5 1.5 0 0 1 3 1.5z"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M4 5.5h3.5L5 10.5M9.5 7h2.8l-2.8 3.5h2.8"/>
</svg>
```

## Open archive

The first one, without an arrow.

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="#00f" fill-opacity="0.3" d="M2.5 7.5L.9 4.2h14.2l-1.6 3.3z"/>
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M2.5 7.5v5a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-5M6.5 10.5h3"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M2.5 7.5h11M2.5 7.5L.9 4.2M13.5 7.5l1.6-3.3"/>
</svg>
```

## Open archive \>

The one with an arrow, and the types in it: `*`, `#`, `#:e`, `cab`, `rar`.

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M3.5 14.5a1 1 0 0 1-1-1v-11a1 1 0 0 1 1-1h5.6l4.4 4.4v7.6a1 1 0 0 1-1 1zM9 1.8v4.2h4.2"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M5.5 9h5M5.5 11.5h5"/>
</svg>
```

## Extract files...

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M5 6.5H3.5a1 1 0 0 0-1 1v5a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-5a1 1 0 0 0-1-1H11"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M8 9.5v-8M5.3 4.2L8 1.5l2.7 2.7"/>
</svg>
```

## Extract Here

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M2.5 5.5v7a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-7"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M8 1.5v8M5.3 6.8L8 9.5l2.7-2.7"/>
</svg>
```

## Extract to "..."

Also good for Windows's own "Extract All...".

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M8.5 13.5H3A1.5 1.5 0 0 1 1.5 12V4A1.5 1.5 0 0 1 3 2.5h2.9a1.5 1.5 0 0 1 1.06.44L8.5 4.5H13A1.5 1.5 0 0 1 14.5 6v2"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M8.5 10.5h6M12.2 8l2.5 2.5-2.5 2.5"/>
</svg>
```

## Test archive

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M7.5 13.5h-4a1 1 0 0 1-1-1v-7M13.5 5.5V8M1.5 2.5h13v3h-13zM6.5 8.5h2"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M9.5 12l1.8 1.8 3.4-3.8"/>
</svg>
```

## Add to archive...

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M7.5 13.5h-4a1 1 0 0 1-1-1v-7M13.5 5.5V8M1.5 2.5h13v3h-13zM6.5 8.5h2"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M12 9.5v5M9.5 12h5"/>
</svg>
```

## Compress and email...

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M7.5 12.5h-5a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1V8M2 4.2l6 4.3 6-4.3"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M12 9.5v5M9.5 12h5"/>
</svg>
```

## Add to "....7z"

Also for `7z` under "Open archive".

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M2.5 5.5v7a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-7M1.5 2.5h13v3h-13z"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M6.3 8h3.4l-2.2 3.7"/>
</svg>
```

## Compress to "....7z" and email

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M8 12.5H2.5a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1V8M2 4.2l6 4.3 6-4.3"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M10.5 10h4l-2.6 4.5"/>
</svg>
```

## Add to "....zip"

Also for `zip` under "Open archive".

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="#00f" fill-opacity="0.3" d="M7 9.5h2v2H7z"/>
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M2.5 5.5v7a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-7M1.5 2.5h13v3h-13z"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M8 5.5V9M7 6.5h2M7 8h2M7 9.5h2v2H7z"/>
</svg>
```

## Compress to "....zip" and email

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M8 12.5H2.5a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1V8M2 4.2l6 4.3 6-4.3"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M10.5 10h3.7l-3.7 4.5h3.7"/>
</svg>
```

## CRC SHA

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M3 1.5h10A1.5 1.5 0 0 1 14.5 3v10a1.5 1.5 0 0 1-1.5 1.5H3A1.5 1.5 0 0 1 1.5 13V3A1.5 1.5 0 0 1 3 1.5z"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M6.8 4.5l-1 7M10.2 4.5l-1 7M4.8 6.7h6.7M4.4 9.3h6.8"/>
</svg>
```

## CRC-32, SHA-256, MD5 and the others

Every checksum in "CRC SHA".

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M6.5 2.5l-1.6 11M11.1 2.5l-1.6 11M2.9 5.8h11M2.2 10.2h11"/>
</svg>
```

## SHA-256 -\> ....sha256

The one that writes a file.

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M7.5 14.5H4a1 1 0 0 1-1-1v-11a1 1 0 0 1 1-1h5L13 5.5V8M8.8 1.8v3.9h4"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M12 9.5v5M9.5 12h5"/>
</svg>
```

## Test archive : Checksum

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <path fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="round" d="M8 14.5H3A1.5 1.5 0 0 1 1.5 13V3A1.5 1.5 0 0 1 3 1.5h10A1.5 1.5 0 0 1 14.5 3v5M6.6 4.5l-.8 5.5M9.8 4.5l-.4 3M4.6 6h6.3M4.3 8.5h4"/>
  <path fill="none" stroke="#00f" stroke-linecap="round" stroke-linejoin="round" d="M9.5 12l1.8 1.8 3.4-3.8"/>
</svg>
```
