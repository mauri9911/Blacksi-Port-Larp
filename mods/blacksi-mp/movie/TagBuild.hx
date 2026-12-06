import haxe.macro.Context;
import haxe.macro.Expr;

/** Le da al root de la película (el clip de arranque de Haxe) el campo que llama el mod. */
class TagBuild {
	public static macro function rootFields():Array<Field> {
		var fields = Context.getBuildFields();
		for (name in ["tag", "size"])
			fields.push({name: name, access: [APublic], kind: FVar(macro :Dynamic), pos: Context.currentPos()});
		return fields;
	}
}
