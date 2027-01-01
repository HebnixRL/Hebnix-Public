#!/bin/sh
# Rebuild garage_menu_ui.swf: the vanilla movie with menus.GarageMenu replaced by GarageMenu.as.
# usage: build.sh <vanilla.swf>
#   vanilla.swf: GFx_GarageMenu.GarageMenu from GFx_GarageMenu_SF.upk, its GFX signature
#   changed to FWS. Needs FFDec (FFDEC=path to ffdec-cli).
set -e
cd "$(dirname "$0")"
FFDEC=${FFDEC:-D:/UPKStudioPlus/tools/ffdec/ffdec-cli.exe}
"$FFDEC" -replace "$1" garage_menu_ui.swf menus.GarageMenu GarageMenu.as
