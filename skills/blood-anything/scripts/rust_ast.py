"""Conservative translation of numeric Rust modules into one Blood namespace."""

import re
from syntax_tree import parser, field, text
from ba import require
from bridge import NUM, ID


def kids(n):
    return [c for c in n.named_children if c.type not in ("line_comment", "block_comment")]


def name(n):
    value = text(field(n, "name"))
    require(
        re.fullmatch(r"[a-zA-Z][a-zA-Z_0-9]*", value),
        f"invalid name at line {n.start_point[0] + 1}",
    )
    return value


def public(n):
    return any(c.type == "visibility_modifier" and text(c) == "pub" for c in kids(n))


class Module:
    def __init__(self, source):
        root = parser("rust").parse(source.encode()).root_node
        require(not root.has_error, "invalid Rust syntax")
        items = kids(root)
        self.path = ""
        while len(items) == 1 and items[0].type == "mod_item":
            module = items[0]
            require(
                public(module) and field(module, "body"),
                "expected public inline module",
            )
            self.path += name(module) + "::"
            items = kids(field(module, "body"))
        self.types = {}
        self.functions = {}
        self.edges = {}
        self.template = {}
        self.decls = []
        self.exports = {}
        self.out = []
        self.special = {}
        self.used_templates = set()
        for node in items:
            require(
                node.type in ("struct_item", "enum_item", "function_item"),
                f"unsupported item {node.type}",
            )
            key = name(node)
            require(key not in self.types and key not in self.functions, "name collision")
            if node.type != "function_item":
                self.types[key] = node
                continue
            require(
                re.fullmatch(ID, key)
                and not field(node, "modifiers")
                and not any(c.type in ("function_modifiers", "where_clause") for c in kids(node)),
                "unsupported function modifiers",
            )
            self.functions[key] = node
            params = field(node, "type_parameters")
            if params:
                require(
                    not public(node)
                    and 1 <= len(kids(params)) <= 4
                    and all(c.type == "type_parameter" for c in kids(params)),
                    "only private helpers with 1..4 type parameters",
                )
                self.template[key] = [name(c) for c in kids(params)]
        for key, node in self.types.items():
            body = field(node, "body")
            require(body and not field(node, "type_parameters"), "only concrete value types")
            if node.type == "struct_item":
                fields = kids(body)
                require(
                    all(
                        c.type == "field_declaration" and text(field(c, "type")) in NUM
                        for c in fields
                    ),
                    "expected named numeric fields",
                )
                decl = (
                    "struct "
                    + key
                    + " { "
                    + ", ".join(name(c) + ": " + text(field(c, "type")) for c in fields)
                    + " }"
                )
            else:
                require(
                    all(
                        c.type == "enum_variant" and not field(c, "body") and not field(c, "value")
                        for c in kids(body)
                    ),
                    "expected unit variants",
                )
                decl = "enum " + key + " { " + ", ".join(name(c) for c in kids(body)) + " }"
            self.decls.append("@derive(Copy)\n" + decl)
        for key, node in self.functions.items():
            if key not in self.template:
                self.function(key, node, {})
        while self.special:
            key, (node, sub) = self.special.popitem()
            if key not in self.edges:
                self.function(key, node, sub)
        require(self.exports, "no public numeric functions")
        require(set(self.template) == self.used_templates, "unused generic helper")
        graph = self.edges.copy()
        while graph:
            leaves = [key for key, edges in graph.items() if not edges.intersection(graph)]
            require(leaves, "recursive calls unsupported")
            for key in leaves:
                del graph[key]

    def function(self, key, node, sub):
        self.sub = sub
        self.calls = set()
        self.edges[key] = self.calls
        args = {}
        for p in kids(field(node, "parameters")):
            require(
                p.type == "parameter"
                and field(p, "pattern").type == "identifier"
                and len(kids(p)) == 2,
                "expected plain parameters",
            )
            arg = text(field(p, "pattern"))
            require(re.fullmatch(ID, arg) and arg not in args, "invalid argument")
            args[arg] = self.ty(field(p, "type"))
        ret = self.ty(field(node, "return_type"))
        self.default_int = (
            ret
            if ret in NUM and ret[0] in "iu" and all(ty == ret for ty in args.values())
            else None
        )
        vis = ""
        if public(node):
            require(
                ret in NUM and all(v in NUM for v in args.values()),
                "only numeric public boundaries",
            )
            self.exports[key] = {"args": args, "result": ret}
            vis = "pub "
        params = ", ".join(f"{k}: {v}" for k, v in args.items())
        self.out.append(f"{vis}fn {key}({params}) -> {ret} " + self.emit(field(node, "body")))

    def ty(self, n):
        t = self.sub.get(text(n), text(n))
        if t in ("String", "&str"):
            return "str"
        if re.fullmatch(r"Vec<(?:" + "|".join(NUM) + ")>", t):
            return t
        if re.fullmatch(
            r"std::collections::HashMap<(?:" + "|".join(NUM) + "), *(?:" + "|".join(NUM) + ")>",
            t,
        ):
            return t.replace("std::collections::HashMap", "Map")
        require(t in NUM or t in self.types, "unsupported type " + t)
        return t

    def emit(self, n):
        require(n is not None, "missing expression")
        k = n.type
        at = lambda key: self.emit(field(n, key))
        children = kids(n)
        if k == "block":
            lines = []
            for i, c in enumerate(children):
                if c.type == "expression_statement":
                    c = kids(c)[0]
                if c.type == "return_expression":
                    require(len(kids(c)) == 1, "expected return value")
                    if n.parent.type != "function_item" or i != len(children) - 1:
                        lines.append("return " + self.emit(kids(c)[0]))
                        continue
                    c = kids(c)[0]
                lines.append(self.emit(c))
            return "{\n" + "\n".join("    " + s.replace("\n", "\n    ") for s in lines) + "\n}"
        if k in (
            "identifier",
            "field_identifier",
            "type_identifier",
            "integer_literal",
            "float_literal",
            "boolean_literal",
        ):
            return text(n)
        if k == "let_declaration":
            require(
                field(n, "pattern").type == "identifier" and not field(n, "alternative"),
                "expected simple binding",
            )
            ty = ": " + self.ty(field(n, "type")) if field(n, "type") else ""
            init = text(field(n, "value"))
            if ty == ": str":
                require(
                    init == "String::new()"
                    or (
                        text(field(n, "type")) == "&str"
                        and field(n, "value").type == "string_literal"
                    ),
                    "expected String::new() or a borrowed literal",
                )
            if ty.startswith(": Vec<"):
                require(init == "Vec::new()", "expected Vec::new()")
            if ty.startswith(": Map<"):
                require(init == "std::collections::HashMap::new()", "expected a new HashMap")
            if not ty and self.default_int and re.fullmatch(r"[0-9]+", text(field(n, "value"))):
                ty = ": " + self.default_int
            return "let " + at("pattern") + ty + " = " + at("value")
        if k == "string_literal":
            require(
                re.fullmatch(r'"[ a-zA-Z0-9_.,:/-]*"', text(n)),
                "unsupported string escape or interpolation",
            )
            return text(n)
        if k == "index_expression":
            return self.emit(children[0]) + "[" + self.emit(children[1]) + "]"
        if k == "type_cast_expression":
            target = self.ty(field(n, "type"))
            require(target in NUM, "expected numeric cast")
            raw = re.sub(r"\s+", "", text(field(n, "value")))
            require(
                target == "u64"
                and ".len()" in raw
                and not re.sub(r"[a-zA-Z][a-zA-Z0-9_]*\.len\(\)|[()+*0-9-]", "", raw),
                "only collection lengths to u64",
            )
            return at("value")
        if k == "binary_expression":
            return f"({at('left')} {text(field(n, 'operator'))} {at('right')})"
        if k == "parenthesized_expression":
            return "(" + self.emit(children[0]) + ")"
        if k == "unary_expression" and text(n)[0] in "-!":
            return "(" + text(n)[0] + self.emit(children[0]) + ")"
        if k in ("assignment_expression", "compound_assignment_expr"):
            require(field(n, "left").type == "identifier", "expected local assignment")
            op = text(field(n, "operator"))
            require(op in ("", "+=", "-=", "*=", "/=", "%="), "unsupported assignment")
            return at("left") + " = " + (at("left") + " " + op[0] + " " if op else "") + at("right")
        if k == "for_expression":
            r = field(n, "value")
            require(
                text(field(n, "pattern")) == "_" or field(n, "pattern").type == "identifier",
                "expected loop variable",
            )
            require(
                r.type == "range_expression"
                and len(kids(r)) == 2
                and "..=" not in text(r)
                and not any(x.type == "label" for x in children),
                "expected for i in a..b",
            )
            var = "ba_index" if text(field(n, "pattern")) == "_" else at("pattern")
            return f"for {var} in {self.emit(kids(r)[0])}..{self.emit(kids(r)[1])} " + at("body")
        if k == "while_expression" and len(children) == 2:
            return "while " + at("condition") + " " + at("body")
        if k == "if_expression":
            alt = field(n, "alternative")
            return (
                "if "
                + at("condition")
                + " "
                + at("consequence")
                + (" else " + self.emit(kids(alt)[0]) if alt else "")
            )
        if k == "struct_expression":
            require(at("name") in self.types, "unknown struct")
            fields = []
            for c in kids(field(n, "body")):
                require(c.type == "field_initializer", "expected explicit fields")
                fields.append(self.emit(field(c, "field")) + ": " + self.emit(field(c, "value")))
            return at("name") + " { " + ", ".join(fields) + " }"
        if k == "field_expression":
            return at("value") + "." + at("field")
        if k == "scoped_identifier" and text(field(n, "path")) in self.types:
            return text(field(n, "path")) + "." + name(n)
        if k == "match_expression":
            arms = []
            for arm in kids(field(n, "body")):
                pattern = field(arm, "pattern")
                require(
                    pattern
                    and len(kids(pattern)) == 1
                    and kids(pattern)[0].type == "scoped_identifier",
                    "expected enum arms",
                )
                arms.append(self.emit(kids(pattern)[0]) + " => " + self.emit(field(arm, "value")))
            return "match " + at("value") + " { " + ", ".join(arms) + " }"
        if k == "call_expression":
            fn = field(n, "function")
            dest = text(fn)
            args = kids(field(n, "arguments"))
            if not args and dest in (
                "Vec::new",
                "String::new",
                "std::collections::HashMap::new",
            ):
                return {
                    "Vec::new": "[]",
                    "String::new": '""',
                    "std::collections::HashMap::new": "Map.new()",
                }[dest]
            if fn.type == "field_expression":
                method = text(field(fn, "field"))
                obj = self.emit(field(fn, "value"))
                if method in ("push", "push_str") and len(args) == 1:
                    return obj + ".push(" + self.emit(args[0]) + ")"
                if method == "len" and not args:
                    return obj + ".len()"
                if (
                    method == "insert"
                    and len(args) == 2
                    and n.parent.type == "expression_statement"
                ):
                    return obj + ".insert(" + self.emit(args[0]) + ", " + self.emit(args[1]) + ")"
            if fn.type == "generic_function":
                base = text(field(fn, "function"))
                types = kids(field(fn, "type_arguments"))
                require(
                    base in self.template
                    and len(types) == len(self.template[base])
                    and all(text(t) in NUM for t in types),
                    "use explicit numeric specializations",
                )
                concrete = [text(t) for t in types]
                dest = base + "_" + "_".join(concrete)
                require(dest not in self.functions, "specialization collision")
                self.used_templates.add(base)
                self.special[dest] = (
                    self.functions[base],
                    dict(zip(self.template[base], concrete)),
                )
            else:
                require(
                    dest in self.functions and dest not in self.template,
                    "unknown call " + dest,
                )
            self.calls.add(dest)
            return dest + "(" + ", ".join(self.emit(c) for c in kids(field(n, "arguments"))) + ")"
        raise ValueError(f"line {n.start_point[0] + 1}: unsupported {k}")

    def code(self):
        return "\n\n".join(["namespace baport", *self.decls, *self.out]) + "\n"
