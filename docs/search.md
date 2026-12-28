# Search

Typing in the search box (`Ctrl+F`) looks for names in the folder you're in and everything below it. The parts below can be put together: `kind:image modified:today -draft`.

| Query | Finds |
|---|---|
| `report` | names containing "report" |
| `"final report"` | that exact text |
| `*.log` or `img_??` | wildcard matches |
| `-draft` | leaves out names containing "draft". A minus works before everything else here too, as in `-ext:pdf` |
| `ext:pdf` | files of one type |
| `kind:image` | pictures, and likewise `video`, `audio`, `doc`, `code`, `archive`, `app`, `folder` |
| `size:>100mb` or `size:1g..5g` | files by size |
| `modified:today` or `date:>2026-01-01` | files by date |
| `hidden:yes` | hidden items |
| `/^img_\d+/` or `re:^img_\d+` | regular expressions |
| `content:budget` or `content:"two words"` | files with that in their text: text files, Word, Excel, PowerPoint, OpenDocument and PDF files. A switch in the search box looks for every word in there too |

The first search in a folder shows what it finds while it's still reading the folder. After that the names are in memory, and every further letter searches those.

**What's left out.** Folders such as app data and `node_modules` aren't searched to begin with. **Settings > Search** has the list. A search you start inside one of them does look there.

**Network drives.** Subfolders on a network drive are only searched when you say so. The bottom bar offers it for the search at hand, and **Settings > Search** has a switch for all of them.

**Inside files.** `content:` or the page sign in the search box looks in text files of any type and encoding, in Word, Excel, PowerPoint and OpenDocument files, and in PDFs up to 64 MB. The results show the line it's in. No index of what's in your files is kept, and files that are only in the cloud are never downloaded for it.

**Saving a search.** `Ctrl+S` or the button in the search box keeps the text, where it looks, its switches and the filter. It then stands in the sidebar under **Searches**, and a click runs it afresh.
