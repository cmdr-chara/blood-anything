"""Optional syntax-aware inventory and call sites. No project imports."""

from functools import lru_cache
import importlib

LANG = {
    ".rs": "rust",
    ".py": "python",
    ".ts": "typescript",
    ".mts": "typescript",
    ".tsx": "tsx",
    ".js": "javascript",
    ".mjs": "javascript",
    ".jsx": "javascript",
    ".go": "go",
    ".rb": "ruby",
    ".sh": "bash",
    ".bash": "bash",
}
DEFS = {
    "function_item",
    "method",
    "function_definition",
    "function_declaration",
    "method_declaration",
    "method_definition",
    "arrow_function",
    "function_expression",
}
IMPORTS = {"import_statement", "import_from_statement", "import_declaration", "use_declaration"}


@lru_cache(maxsize=8)
def parser(language):
    try:
        from tree_sitter import Parser, Language

        module = importlib.import_module(
            "tree_sitter_" + ("typescript" if language == "tsx" else language)
        )
        method = "language_" + language if language in ("typescript", "tsx") else "language"
        return Parser(Language(getattr(module, method)()))
    except (ImportError, AttributeError, TypeError) as e:
        raise ValueError("install requirements-ast.txt in the active virtual environment") from e


def field(node, key):
    return node.child_by_field_name(key)


def text(node):
    return node.text.decode("utf-8") if node else ""


def analyze(ext, source):
    if ext not in LANG:
        return {}
    try:
        root = parser(LANG[ext]).parse(source.encode()).root_node
    except ValueError:
        return {}
    if root.has_error:
        return {"parser": "tree-sitter", "syntax_error": True, "functions": []}
    stack = [(root, None)]
    functions = []
    imports = []
    while stack:
        node, owner = stack.pop()
        if node.type in DEFS:
            name = text(field(node, "name"))
            if not name and node.parent.type == "variable_declarator":
                name = text(field(node.parent, "name"))
            owner = {"name": name or "<anonymous>", "line": node.start_point[0] + 1, "calls": []}
            functions.append(owner)
        elif node.type in ("call_expression", "call") and owner:
            callee = field(node, "function")
            if callee and callee.type in (
                "identifier",
                "field_expression",
                "scoped_identifier",
                "member_expression",
                "attribute",
                "selector_expression",
                "generic_function",
            ):
                name = text(callee)[:120]
                if name not in owner["calls"] and len(owner["calls"]) < 24:
                    owner["calls"].append(name)
        elif node.type in IMPORTS:
            imports.append(text(node)[:160])
        stack.extend((child, owner) for child in reversed(node.named_children))
    names = {f["name"] for f in functions}
    for fn in functions:
        fn["local_calls"] = [call for call in fn["calls"] if call in names]
    return {
        "parser": "tree-sitter",
        "functions": functions[:40],
        "dependencies": imports[:30],
        "function_count": len(functions),
    }
