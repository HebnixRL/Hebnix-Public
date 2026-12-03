# Troubleshooting

Most problems come from Rocket League updating, or from game files that no
longer match Hebnix's copies of the originals. Try the quick fix first. If it
doesn't help, do the full reset.

Close Rocket League before every step.

## Quick fix: repatch

1. Open Hebnix and wait for **Live Cosmetics** on the Home dashboard to stop
   saying Installing.
2. If the Console tab says **Rocket League files changed**, click
   **Repatch All**. Otherwise type `repatch all` in the Console and press Enter.
3. Wait for it to finish, then start Rocket League.

## Full reset

Use this when the quick fix fails, or Hebnix keeps saying files changed outside
Hebnix. Do the steps in this order.

1. **Delete backups.** In Hebnix, go to Settings > System and click
   **Delete backups**, then **Yes, delete backups**. This deletes Hebnix's
   copies of the original game files, which are out of date after a game update.
2. **Close Hebnix**, including from the tray. If it stays open it could patch
   the game before you verify, and then treat those modded files as originals.
3. **Verify game files.**
   - Epic Games Launcher: Library > the three dots on Rocket League > Manage >
     **Verify**.
   - Steam: right-click Rocket League > Properties > Installed Files >
     **Verify integrity of game files**.

   Wait until it finishes. This puts back clean game files.
4. **Open Hebnix again.** Wait for Live Cosmetics on the Home dashboard to say
   Installed. Then type `repatch all` in the Console to put your items back
   on.

## Still broken?

Ask in the [Hebnix Discord](https://discord.gg/yr6xXb5wQd). Include what the
Home dashboard and the Console say, and a screenshot of the error if there is
one.
