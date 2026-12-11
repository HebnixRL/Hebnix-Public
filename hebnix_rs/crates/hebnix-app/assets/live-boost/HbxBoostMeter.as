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
    import flash.utils.Timer;
    import flash.events.TimerEvent;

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
        private var timer:Timer = new Timer(500);
        private var revision:String = "";
        private var retryAt:Object = {};
        private var attempts:Object = {};
        private var hooks:Object;
        private var active:Boolean = true;
        private const layers:Array = ["Background", "Fill", "FillTintablePortion", "Glow"];

        public function HbxBoostMeter(screen:Object) {
            owner = screen;
            meter = owner.boostMeterView;
            timer.addEventListener(TimerEvent.TIMER, poll);
            if (owner.stage) timer.start();
            owner.addEventListener(Event.REMOVED_FROM_STAGE, removed);
            owner.addEventListener(Event.ADDED_TO_STAGE, added);
        }
        private function removed(event:Event):void {
            if (event.target !== owner) return;
            active = false;
            timer.stop();
            owner.removeEventListener(Event.ENTER_FRAME, onFrame);
            for (var key:String in loading) {
                try { Loader(loading[key].loader).close(); } catch (error:Error) {}
            }
            loading = {};
        }
        private function added(event:Event):void {
            if (event.target !== owner) return;
            active = true;
            timer.start();
            for (var layer:String in images) { owner.addEventListener(Event.ENTER_FRAME, onFrame); break; }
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
        private function query(key:String):String {
            if (!hooks) hooks = getDefinitionByName("projectx.proxy.UIShellHooks");
            return String(hooks.SHELL_CallUnrealFunction("GFxShell_TA", "Shell", 0, "GetKeyForAction", key, false));
        }
        private function poll(event:TimerEvent):void {
            if (!active || !owner.stage) return;
            if (!meter) meter = owner.boostMeterView;
            if (!meter) return;
            try {
                var path:String = query("HbxLive.boost-meter.Background");
                if (path != "0" && path.indexOf(".BoostMeter_Background") < 0) return;
                if (revision != path) {
                    revision = path;
                    retryAt = {};
                    attempts = {};
                    for (var key:String in loading) {
                        try { Loader(loading[key].loader).close(); } catch (cancelError:Error) {}
                    }
                    loading = {};
                    if (path == "0") {
                        for (key in applied) images[key] = originals[key];
                        generation++;
                        onFrame(null);
                        owner.removeEventListener(Event.ENTER_FRAME, onFrame);
                        images = {}; applied = {}; rendered = {};
                    }
                }
                if (path == "0") return;
                var prefix:String = path.substring(0, path.lastIndexOf("_") + 1);
                for each (var layer:String in layers) {
                    var expected:String = prefix + layer;
                    if (applied[layer] == expected || loading[layer] || timer.currentCount < int(retryAt[layer])) continue;
                    // A layer that fails three times stays stock until the selection changes,
                    // so a missing package cannot cause a synchronous load hitch every few seconds.
                    if (int(attempts[layer]) >= 3) continue;
                    attempts[layer] = int(attempts[layer]) + 1;
                    // Space out package preparation and back off failed images for five seconds.
                    retryAt[layer] = timer.currentCount + 10;
                    if (query("HbxBoostLoad." + expected) == expected) load(layer, expected);
                    break;
                }
            } catch (error:Error) {}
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
                    owner.addEventListener(Event.ENTER_FRAME, onFrame);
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
        private function applyBitmap(layer:String):void {
            if (!images[layer]) return;
            var image:Bitmap = bitmap(layer);
            if (image && image.bitmapData !== images[layer]) image.bitmapData = images[layer];
        }
        private function onFrame(event:Event):void {
            if (!active || !owner.stage) return;
            if (!meter) meter = owner.boostMeterView;
            if (!meter) return;
            try {
            applyBitmap("Background");
            applyBitmap("Glow");
            draw("Fill", meter.getChildByName("fillProgressBar"));
            draw("FillTintablePortion", meter.getChildByName("fillProgressBarTinted"));
            } catch (drawError:Error) {}
        }
    }
}
