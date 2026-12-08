#!/bin/sh
# Rebuild workshop_menu_ui.swf: the vanilla movie with menus.WorkshopMenu replaced by WorkshopMenu.as.
# usage: build.sh <vanilla.swf>
#   vanilla.swf: GFX_WorkshopMenu.WorkshopMenu from GFX_WorkshopMenu_SF.upk (upks gfx-extract),
#   its GFX signature changed to FWS. Needs FFDec (FFDEC=path to ffdec-cli).
set -e
cd "$(dirname "$0")"
FFDEC=${FFDEC:-D:/UPKStudioPlus/tools/ffdec/ffdec-cli.exe}
"$FFDEC" -replace "$1" workshop_menu_ui.swf menus.WorkshopMenu WorkshopMenu.as
