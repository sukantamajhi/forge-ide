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
    vscode.languages.registerDocumentRangeFormattingEditProvider(sel, {
      provideDocumentRangeFormattingEdits(document, range, options) {
        return [vscode.TextEdit.replace(range, `[${document.getText(range)}|${options.tabSize}]`)];
      },
    }),
    vscode.languages.registerCodeActionsProvider(sel, {
      provideCodeActions(document, range, context) {
        const fix = new vscode.CodeAction('Fix: ' + (context.diagnostics[0] ? context.diagnostics[0].message : 'nothing'), vscode.CodeActionKind.QuickFix);
        fix.isPreferred = true;
        fix.edit = new vscode.WorkspaceEdit();
        fix.edit.replace(document.uri, range, 'FIXED');
        const withCommand = new vscode.CodeAction('Run it', vscode.CodeActionKind.Refactor);
        withCommand.command = { command: 'provider-ext.run', title: 'Run it' };
        return [fix, withCommand, { title: 'bare', command: 'provider-ext.bare' }];
      },
    }),
    // A broken provider must not stop the others.
    vscode.languages.registerHoverProvider(sel, { provideHover() { throw new Error('boom'); } }),
  );
};
