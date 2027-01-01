# Buzón

Buzón is the email client of the Nodalia suite: native, written in Rust, with no telemetry,
remote content blocked by default and credentials kept in the system keyring.

## What's new in 0.4.1

- On a desktop that can't use the graphics card, Buzón keeps the previous design. The new one, drawn by the processor, was very slow there and the window closed by itself

## What's new in 0.4.0

- A new design, drawn with Nodalia UI: sidebar, message list, reading pane, contacts, attachments, the composer's bar, the Settings categories and adding an account. Without OpenGL, or with a screen reader, the previous design stays; `BUZON_NUI=0` asks for it
- The Nodalia Arco typeface and new Nodalia icons
- Much of the engine is rewritten: formats, settings, cache, contacts, Microsoft 365 and JMAP. Your accounts and stored mail stay

## What's new in 0.3.0

- Buzón now speaks every language of the suite: 30, with 21 new ones. The translations are automated drafts without native review
- A new icon, drawn by Nodalia; Preferences lets you switch to two other drawings
- The app's name can be read in the light theme on the welcome screen, where it was white on light grey

## What's new in 0.2.2

- About follows the rest of the Nodalia suite: what Buzón is and its links on one short page, with the release notes and the credits a click away
- Settings → Appearance no longer grows wider than a narrow window and hides its close button: the theme gallery takes fewer columns
- A long choice in a Settings list takes a second line instead of squeezing the row's title into a column of words
- The second group of the Settings sidebar is called Application, rather than repeating the window's title
- "IMAP/POP3 Account", the "or" between two shortcuts and the release notes' own titles are translated
- A signature in a message sent as flowed text is no longer glued to the line before it

## What's new in 0.2.1

- Deleting, archiving and moving mail reaches the server on iCloud and other servers that close idle connections: a command sent down a connection the server had closed was lost, and the mail came back with the next sync
- A delete or move the server really refuses puts the message back in its folder at once, with the error
- After a delete, Buzón checks that the server removed the message, and tries another way if it kept it
- Messages another program left flagged as deleted are not listed

## What's new in 0.2.0

- Every icon is the Nodalia Design Language's: some fifty that still had a heavier, filled drawing (reply, forward, attach, the format bar, archive, inbox, filter, contacts, the file types) share Nodalia's stroke now
- On Nodalix OS, "Open Online Accounts" opens Nodalix's Settings instead of doing nothing
- The entries that open the desktop's contacts app, and the integration with its file manager, show only where those apps are installed
- Buttons that come in pairs, such as Send and its menu, are drawn as one piece again
- Rows that state a fact in a contact's or an account's card show the name small and the value prominent
- About and the launcher describe Buzón as the email client of the Nodalia suite

## What's new in 0.1.13

- The light theme reads when the system is dark or in high contrast: row titles in Preferences, a contact's details and the composer's "From" field no longer come out white on white
- In the colour themes, error and warning text, the star of a starred message and the file-type icons wear the theme's error and warning colours instead of white or black
- The account's Storage row shows its bar
- The swipe-to-delete icon is red on its pale ground instead of white
- The attachment viewer's buttons are white on its dark ground in the light theme too

## What's new in 0.1.12

- Deleting or moving mail works again on servers without the MOVE command, iCloud among them: the folder name reached the server written twice over, so the move was refused and the mail came back on the next sync

## What's new in 0.1.11

- Looking for updates no longer fails with GitHub's request limit when several people or programs share a network: Buzón reads GitHub's release pages, which have no hourly limit, and only falls back to its API if those do not answer

## What's new in 0.1.10

- Collapsing the sidebar and opening it again no longer shows two sets of window controls
- Sending an edited draft no longer stops the mail worker if the Sent listing fails
- The mail libraries (`async-imap`, `mail-parser`, `rusqlite`) are up to date

## What's new in 0.1.9

- The AppImage carries its version in the file name (`Buzon-0.1.9-x86_64.AppImage`), so Nodalia Launcher and the Nodalix Store can install and update it

## What's new in 0.1.8

- Fixes a 0.1.6 stylesheet bug that left the sidebar transparent; the AppImage dock icon uses an absolute PNG path so GNOME can show it without waiting on the icon cache
- The To, Cc and Bcc row of the composer lines up with From and Subject again
- The sidebar, the message list and the reader are three NDL islands, like the other Nodalia apps

## What's new in 0.1.7

- Two messages that still appeared in English in the Spanish interface are translated, and a test keeps the Spanish catalog complete

## What's new in 0.1.6

- On AppImage, a Gear Lever / Nodalix launcher with a generic mail icon is repaired in place so GNOME shows Buzón's own icon; the collapsed sidebar Add button no longer clips; the UI paints from Nodalia `--ndl-*` tokens

## What's new in 0.1.5

- On Linux, the AppImage window groups under the correct GNOME dock icon again, ships with the execute bit set, and no longer loses icons to a theme-name clash

## What's new in 0.1.4

- Every language is now fully translated: Catalan, French, German, Greek, Hungarian, Italian, Polish, Portuguese (Brazil and Portugal), Russian and Spanish, including settings, address books, mail merge, calendar invitations and AI agent access

## What's new in 0.1.3

- A new app icon: a sharper portrait of Rowland Hill with a clean cut-out

## What's new in 0.1.2

- Updates from inside the app: Buzón tells you when a new version is out, and the AppImage installs it with one click
- Check for Updates… in the Help menu, the global menu and the command palette

## What's new in 0.1.1

- The welcome wizard, notices, console mode and avatars are drawn in the Nodalia design, with every color from its tokens and no gradients
- The default theme is called Nodalia, and its thumbnail shows Nodalia's real colors

## What's new in 0.1.0

### First release:

- Several accounts at once over IMAP, POP3 or JMAP, with one combined inbox
- The whole mailbox synced and searchable
- Rich text, Markdown, HTML or plain text, chosen per message
- An Outbox for mail that cannot go out yet, and sending later
- OpenPGP with the GnuPG already on your computer
- Filters, tags, conversations and single-key shortcuts
- Drawn in the Nodalia design: rounded panels, the app menu in the header and in the top bar's global menu, and round window controls on Linux that you can swap for your desktop's own
