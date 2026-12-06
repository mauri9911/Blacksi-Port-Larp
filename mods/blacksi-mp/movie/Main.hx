// Nametag estilo PC/Xbox (Blacksi MP) sin delay + icono vectorial de monitor PC.
import flash.display.Bitmap;
import flash.display.BitmapData;
import flash.display.Sprite;
import flash.filters.GlowFilter;
import flash.text.Font;
import flash.text.TextField;
import flash.text.TextFieldAutoSize;
import flash.text.TextFormat;
import flash.text.TextFormatAlign;

@:font("DejaVuSans-Bold.ttf", " -~¡¿áéíóúñÁÉÍÓÚÑüÜ")
class TagFont extends Font {}

@:bitmap("pc_icon.png")
class PcIconData extends BitmapData {}

class Tag extends Sprite {
	static inline var W = 1920.0;
	static inline var H = 1080.0;

	var box:Sprite;
	var icon:Sprite;
	var bar:Sprite;
	var label:TextField;

	public function new() {
		super();
		Font.registerFont(TagFont);
		box = new Sprite();
		box.visible = false;
		addChild(box);

		// Icono PNG transparente de PC (monitor + gabinete) escalado a 26x26 px
		icon = new Sprite();
		var bmp = new Bitmap(new PcIconData(64, 64));
		bmp.smoothing = true;
		bmp.width = 26;
		bmp.height = 26;
		icon.addChild(bmp);
		icon.filters = [new GlowFilter(0x000000, 0.95, 3, 3, 5)];
		box.addChild(icon);

		label = new TextField();
		label.embedFonts = true;
		label.selectable = false;
		label.autoSize = TextFieldAutoSize.LEFT;
		label.defaultTextFormat = new TextFormat(new TagFont().fontName, 24, 0xFFFFFF, null, null, null, null, null, TextFormatAlign.LEFT);
		label.filters = [new GlowFilter(0x000000, 0.95, 4, 4, 6)];
		box.addChild(label);

		// Barra de vida verde estilo GTA Online debajo del nombre
		bar = new Sprite();
		box.addChild(bar);
	}

	@:keep public function tag(x:Float, y:Float, name:String):Bool {
		if (x < 0 || name == null || name == "") {
			box.visible = false;
			return true;
		}
		var isMultiline = name.indexOf("\n") >= 0;
		if (label.text != name) label.text = name;

		if (isMultiline) {
			icon.visible = false;
			bar.visible = false;
			label.x = 0;
			label.y = 0;
		} else {
			icon.visible = true;
			bar.visible = true;
			icon.x = 0;
			icon.y = 4;
			label.x = 28;
			label.y = 0;
			var bw = Math.max(label.width, 64.0);
			var bg = bar.graphics;
			bg.clear();
			bg.beginFill(0x000000, 0.7);
			bg.drawRect(28, label.height + 1, bw, 6);
			bg.endFill();
			bg.beginFill(0x38D36B, 0.95);
			bg.drawRect(29, label.height + 2, bw - 2, 4);
			bg.endFill();
		}

		var sw = stage != null && stage.stageWidth > 0 ? stage.stageWidth : W;
		var sh = stage != null && stage.stageHeight > 0 ? stage.stageHeight : H;
		var totalW = isMultiline ? label.width : (28 + label.width);
		box.x = isMultiline ? (x * sw) : (x * sw - totalW / 2);
		box.y = isMultiline ? (y * sh) : (y * sh - (label.height + 10));
		box.visible = true;
		return true;
	}

	@:keep public function size():String {
		return stage == null ? "sin escenario" : stage.stageWidth + "x" + stage.stageHeight;
	}
}

class Main {
	static function main() {
		var t = new Tag();
		var root:Dynamic = flash.Lib.current;
		root.addChild(t);
		root.tag = t.tag;
		root.size = t.size;
	}
}
