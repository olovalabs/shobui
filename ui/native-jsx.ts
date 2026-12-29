import type { PluginObj, types as BabelTypes } from "@babel/core";
import { builtins } from "./src/elements";

type Builtin = keyof typeof builtins;
type NativeImport = Builtin | "List";

function isBuiltin(name: string): name is Builtin {
  return Object.prototype.hasOwnProperty.call(builtins, name);
}

export function nativeJsx({ types: t }: { types: typeof BabelTypes }): PluginObj {
  return {
    name: "shobui-native-jsx",
    visitor: {
      Program(program) {
        const imports = new Set<NativeImport>();
        program.traverse({
          JSXElement(path) {
            const { openingElement, closingElement } = path.node;
            const name = openingElement.name;
            if (!t.isJSXIdentifier(name) || path.scope.hasBinding(name.name)) return;
            if (name.name === "List") imports.add("List");
            if (!isBuiltin(name.name)) return;
            const tag = builtins[name.name];
            openingElement.name = t.jsxIdentifier(tag);
            if (closingElement) closingElement.name = t.jsxIdentifier(tag);
          },
          ReferencedIdentifier(path) {
            const name = path.node.name;
            if (path.isIdentifier() && (isBuiltin(name) || name === "List") && !path.scope.hasBinding(name)) imports.add(name);
          },
        });
        if (imports.size) {
          const specifiers = Array.from(imports, name => t.importSpecifier(t.identifier(name), t.identifier(name)));
          program.unshiftContainer("body", t.importDeclaration(specifiers, t.stringLiteral("@shobui/ui")));
        }
      },
    },
  };
}
