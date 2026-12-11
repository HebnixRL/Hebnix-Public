package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.Loader;
    import flash.display.Shape;
    import flash.events.Event;
    import flash.events.IOErrorEvent;
    import flash.geom.Matrix;
    import flash.net.URLRequest;
    import flash.utils.getDefinitionByName;
    import flash.utils.getTimer;

    // Runs in HudScreen's application domain, where the nested HUD is rendered.
    // The build inserts the stock fill-frame paths extracted from this movie.
    public final class HbxBoostMeter {
        private static const PATHS:Object = __GEOMETRY__;
        private var owner:Object;
        private var meter:Object;
        private var images:Object = {};
        private var originals:Object = {};
        private var applied:Object = {};
        private var loading:Object = {};
        private var rendered:Object = {};
        private var generation:int = 0;
        private var nextPoll:int = 0;
        private var active:Boolean = true;
        private const layers:Array = ["Background", "Fill", "FillTintablePortion", "Glow"];

        public function HbxBoostMeter(screen:Object) {
            owner = screen;
            meter = owner.boostMeterView;
            owner.addEventListener(Event.ENTER_FRAME, onFrame);
            owner.addEventListener(Event.REMOVED_FROM_STAGE, removed);
            owner.addEventListener(Event.ADDED_TO_STAGE, added);
        }
        private function removed(event:Event):void {
            if (event.target !== owner) return;
            active = false;
            owner.removeEventListener(Event.ENTER_FRAME, onFrame);
            for (var key:String in loading) {
                try { Loader(loading[key].loader).close(); } catch (error:Error) {}
            }
            loading = {};
        }
        private function added(event:Event):void {
            if (event.target !== owner || active) return;
            active = true;
            nextPoll = 0;
            owner.addEventListener(Event.ENTER_FRAME, onFrame);
        }
        private function bitmap(layer:String):Bitmap {
            var clip:Object = meter.getChildByName(layer == "Background" ? "backgroundMovieClip" : "glowMovieClip");
            return clip && clip.numChildren > 0 ? clip.getChildAt(0) as Bitmap : null;
        }
        private function stock(layer:String):BitmapData {
            if (originals[layer]) return originals[layer] as BitmapData;
            if (layer == "Background" || layer == "Glow") {
                var image:Bitmap = bitmap(layer);
                if (image) originals[layer] = image.bitmapData;
            } else {
                var imageClass:Class = owner.loaderInfo.applicationDomain.getDefinition("BoostMeter_" + layer) as Class;
                originals[layer] = new imageClass(0, 0);
            }
            return originals[layer] as BitmapData;
        }
        private function poll():void {
            var hooks:Object = getDefinitionByName("projectx.proxy.UIShellHooks");
            for each (var layer:String in layers) {
                var request:String = String(hooks.SHELL_CallUnrealFunction(
                    "GFxShell_TA", "Shell", 0, "GetKeyForAction", "HbxLive.boost-meter." + layer, false));
                if (request == "" || request == "0" || request == "null") {
                    if (loading[layer]) {
                        try { Loader(loading[layer].loader).close(); } catch (cancelError:Error) {}
                        delete loading[layer];
                    }
                    if (applied[layer] && applied[layer] != "0") {
                        images[layer] = stock(layer);
                        applied[layer] = "0";
                        generation++;
                    }
                    continue;
                }
                if (applied[layer] == request || loading[layer] && loading[layer].path == request) continue;
                try { load(layer, request); }
                catch (loadError:*) {}
            }
        }
        private function load(layer:String, request:String):void {
            stock(layer);
            if (loading[layer]) {
                try { Loader(loading[layer].loader).close(); } catch (error:Error) {}
            }
            var loader:Loader = new Loader();
            loading[layer] = {path:request, loader:loader};
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, function(event:Event):void {
                if (!active || !loading[layer] || loading[layer].loader !== loader) return;
                var image:Bitmap = loader.content as Bitmap;
                if (image && image.bitmapData) {
                    images[layer] = image.bitmapData;
                    applied[layer] = request;
                    generation++;
                }
                delete loading[layer];
            });
            loader.contentLoaderInfo.addEventListener(IOErrorEvent.IO_ERROR, function(event:IOErrorEvent):void {
                if (loading[layer] && loading[layer].loader === loader) {
                    delete loading[layer];
                }
            });
            // UE3's Scaleform image loader resolves img:// to loaded Texture2D.
            try { loader.load(new URLRequest("img://" + request)); }
            catch (error:Error) { delete loading[layer]; }
        }
        private function draw(layer:String, clip:Object):void {
            if (!images[layer] || !clip || clip.numChildren == 0) return;
            var full:Bitmap = clip.getChildAt(0) as Bitmap;
            if (full) {
                if (full.bitmapData !== images[layer]) full.bitmapData = images[layer];
                return;
            }
            var shape:Shape = clip.getChildAt(0) as Shape;
            if (!shape) return;
            var previous:Object = rendered[layer];
            if (previous && previous.shape === shape && previous.frame == clip.currentFrame && previous.generation == generation) return;
            var frame:Object = PATHS[layer][clip.currentFrame - 1];
            if (!frame) return;
            var m:Array = frame.matrix;
            var g:Object = shape.graphics;
            g.clear();
            g.beginBitmapFill(images[layer], new Matrix(m[0], m[1], m[2], m[3], m[4], m[5]), true, true);
            var path:Array = frame.path;
            var at:int = 0;
            while (at < path.length) {
                var command:int = path[at++];
                if (command == 1) { g.moveTo(path[at], path[at + 1]); at += 2; }
                else if (command == 2) { g.lineTo(path[at], path[at + 1]); at += 2; }
                else if (command == 3) { g.curveTo(path[at], path[at + 1], path[at + 2], path[at + 3]); at += 4; }
            }
            g.endFill();
            rendered[layer] = {shape:shape, frame:clip.currentFrame, generation:generation};
        }
        private function onFrame(event:Event):void {
            if (!active || !owner.stage) return;
            if (!meter) meter = owner.boostMeterView;
            if (!meter) return;
            var now:int = getTimer();
            if (now >= nextPoll) {
                nextPoll = now + 500;
                try { poll(); } catch (error:Error) {}
            }
            try {
            for each (var layer:String in ["Background", "Glow"]) {
                var image:Bitmap = bitmap(layer);
                if (image && images[layer] && image.bitmapData !== images[layer]) image.bitmapData = images[layer];
            }
            draw("Fill", meter.getChildByName("fillProgressBar"));
            draw("FillTintablePortion", meter.getChildByName("fillProgressBarTinted"));
            } catch (drawError:Error) {}
        }
    }
}
