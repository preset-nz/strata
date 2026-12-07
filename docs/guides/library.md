---
title: The library
summary: Where Strata keeps your images and catalogue, what it does with the originals, and how to back it up.
order: 2
---

# The library

Strata copies every image it imports into its library, and keeps the catalogue of what it has learned about them beside the copies. The library is one thing on disk: `Strata Library.strata` in your Pictures folder, on the Mac and on Windows.

Finder shows it as a single item, like a Photos library. Windows Explorer shows a plain folder holding `store` and `catalog.sqlite`. Don't move, rename or edit either by hand: Strata finds them by name and position.

## To back up the library

1. Quit Strata.
2. Copy `Strata Library.strata`, whole, to your backup disk.

To restore it, put the copy back in Pictures with Strata quit.

**Note:** on Windows, when OneDrive backs up your Pictures folder, the library sits in `OneDrive\Pictures`. OneDrive syncing the catalogue while Strata writes to it can lock it or leave conflicting copies. Turn off OneDrive's backup of Pictures, or exclude the library, until Strata lets you choose where the library lives.

## Settings ▸ Ingest

Open the settings with **Strata ▸ Settings…** (⌘,).

**Leave source files in place** On by default. When on, the originals stay in the folder you imported from. When off, each original moves to the system Trash once it is imported or found to be a duplicate, and the import confirmation says so before you continue.

## See also

- [Get started](getting-started.md)
