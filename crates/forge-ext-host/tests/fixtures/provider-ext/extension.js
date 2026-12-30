const vscode = require('vscode');

exports.activate = (context) => {
  const sel = { language: 'plaintext' };
  context.subscriptions.push(
    vscode.languages.registerCompletionItemProvider(sel, {
      provideCompletionItems(document, position) {
        const item = new vscode.CompletionItem('hello_world', vscode.CompletionItemKind.Function);
        item.detail = 'from the extension';
        item.insertText = new vscode.SnippetString('hello(${1:name}, $2)$0');
        const list = new vscode.CompletionList([item, 'skipped-not-an-item'.length ? { label: 'plain' } : null]);
        return list;
      },
    }, '.'),
    vscode.languages.registerHoverProvider(sel, {
      provideHover(document, position) {
        return new vscode.Hover([new vscode.MarkdownString('**line** ' + position.line), 'second']);
      },
    }),
    vscode.languages.registerDefinitionProvider(sel, {
      provideDefinition(document) {
        return new vscode.Location(document.uri, new vscode.Range(0, 1, 0, 4));
      },
    }),
    vscode.languages.registerDocumentFormattingEditProvider(sel, {
      provideDocumentFormattingEdits(document, options) {
        return [vscode.TextEdit.replace(new vscode.Range(0, 0, 0, 3), 'X'.repeat(options.tabSize))];
      },
    }),
    // A broken provider must not stop the others.
    vscode.languages.registerHoverProvider(sel, { provideHover() { throw new Error('boom'); } }),
  );
};
