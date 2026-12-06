// El cartel con el nombre del otro jugador sobre su cabeza (Blacksi MP). El mod llama
// `root.tag(x, y, nombre)` con la posición en pantalla (0..1) unas veces por segundo, o
// `root.tag(-1, -1, "")` para esconderlo; la película lo desliza hasta ahí cada cuadro, así no salta.
//
// Build: ./build.sh (Haxe 4); tag.gfx queda en el repo.

import flash.display.Sprite;
import flash.events.Event;
import flash.filters.GlowFilter;
import flash.text.Font;
import flash.text.TextField;
import flash.text.TextFieldAutoSize;
import flash.text.TextFormat;
import flash.text.TextFormatAlign;

@:font("DejaVuSans-Bold.ttf", " -~¡¿áéíóúñÁÉÍÓÚÑüÜ")
class TagFont extends Font {}

class Tag extends Sprite {
	static inline var W = 1920.0;
	static inline var H = 1080.0;

	var label:TextField;
	var tx = 0.0;
	var ty = 0.0;
	var shown = false;

	public function new() {
		super();
		Font.registerFont(TagFont);
		label = new TextField();
		label.embedFonts = true;
		label.selectable = false;
		label.autoSize = TextFieldAutoSize.CENTER;
		label.defaultTextFormat = new TextFormat(new TagFont().fontName, 26, 0xFFFFFF, null, null, null, null, null, TextFormatAlign.CENTER);
		label.filters = [new GlowFilter(0x000000, 0.9, 4, 4, 6)];
		label.visible = false;
		addChild(label);
		addEventListener(Event.ENTER_FRAME, tick);
	}

	@:keep public function tag(x:Float, y:Float, name:String):Bool {
		if (x < 0 || name == null || name == "") {
			shown = false;
			label.visible = false;
			return true;
		}
		if (label.text != name) label.text = name;
		// El lienzo de la interfaz del juego no es el de la película (en la Series X es 3840x2160):
		// se usa el tamaño real del escenario, con 1920x1080 si todavía no se sabe.
		var sw = stage != null && stage.stageWidth > 0 ? stage.stageWidth : W;
		var sh = stage != null && stage.stageHeight > 0 ? stage.stageHeight : H;
		tx = x * sw - label.width / 2;
		ty = y * sh - label.height;
		if (!shown) {
			label.x = tx;
			label.y = ty;
		}
		shown = true;
		label.visible = true;
		return true;
	}

	/** El tamaño del escenario, "ancho x alto" (para el log del mod). */
	@:keep public function size():String {
		return stage == null ? "sin escenario" : stage.stageWidth + "x" + stage.stageHeight;
	}

	function tick(_:Event) {
		if (!shown) return;
		label.x += (tx - label.x) * 0.35;
		label.y += (ty - label.y) * 0.35;
	}
}

class Main {
	static function main() {
		var t = new Tag();
		var root:Dynamic = flash.Lib.current;
		root.addChild(t);
		root.tag = t.tag;
		root.size = t.size;
		#if tag_preview
		t.tag(0.5, 0.4, "TooYumi.");
		#end
	}
}
