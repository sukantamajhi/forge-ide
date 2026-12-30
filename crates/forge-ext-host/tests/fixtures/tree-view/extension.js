// A small extension for testing Bracer's tree views. It uses only the public `vscode` API.
const vscode = require('vscode');
const path = require('path');

function activate(context) {
  const authors = [
    { name: 'Le Guin', books: [{ title: 'The Dispossessed', year: 1974 }, { title: 'Always Coming Home', year: 1985 }] },
    { name: 'Lem', books: [{ title: 'Solaris', year: 1961 }] },
  ];
  for (const a of authors) for (const b of a.books) b.author = a;

  const changed = new vscode.EventEmitter();
  const books = {
    onDidChangeTreeData: changed.event,
    getChildren: (e) => (e ? e.books : authors),
    getParent: (e) => e.author,
    getTreeItem(e) {
      if (e.books) {
        const item = new vscode.TreeItem(e.name, e === authors[0] ? vscode.TreeItemCollapsibleState.Expanded : vscode.TreeItemCollapsibleState.Collapsed);
        item.iconPath = new vscode.ThemeIcon('account', new vscode.ThemeColor('charts.blue'));
        item.description = String(e.books.length);
        return item;
      }
      const item = new vscode.TreeItem(e.title);
      item.id = `book-${e.year}`;
      item.description = String(e.year);
      item.tooltip = new vscode.MarkdownString(`**${e.title}** by ${e.author.name}`);
      item.contextValue = 'book';
      item.iconPath = new vscode.ThemeIcon('book');
      item.command = { command: 'shelf.open', title: 'Open', arguments: [e] };
      item.checkboxState = e.read ? vscode.TreeItemCheckboxState.Checked : vscode.TreeItemCheckboxState.Unchecked;
      return item;
    },
  };
  const view = vscode.window.createTreeView('shelf.books', { treeDataProvider: books, showCollapseAll: true });
  const count = () => { view.badge = { value: authors.reduce((n, a) => n + a.books.length, 0), tooltip: 'books' }; };
  count();
  view.message = 'Tick what you have read.';
  view.onDidChangeCheckboxState((e) => { for (const [book, state] of e.items) { book.read = state === vscode.TreeItemCheckboxState.Checked; } });
  for (const [name, event] of Object.entries({ expand: view.onDidExpandElement, collapse: view.onDidCollapseElement })) {
    event((e) => console.log(`${name} ${e.element.name}`));
  }

  const wishes = [];
  const wished = new vscode.EventEmitter();
  context.subscriptions.push(
    view,
    vscode.window.registerTreeDataProvider('shelf.wishes', { onDidChangeTreeData: wished.event, getChildren: () => wishes, getTreeItem: (w) => new vscode.TreeItem(w) }),
    vscode.window.registerTreeDataProvider('shelf.files', {
      getChildren: async () => vscode.workspace.workspaceFolders ? (await vscode.workspace.fs.readDirectory(vscode.workspace.workspaceFolders[0].uri)).filter(([, kind]) => kind === vscode.FileType.File).map(([name]) => vscode.Uri.file(path.join(vscode.workspace.workspaceFolders[0].uri.fsPath, name))) : [],
      getTreeItem(uri) {
        const item = new vscode.TreeItem(uri);
        item.command = { command: 'vscode.open', title: 'Open', arguments: [uri, { selection: new vscode.Range(1, 0, 1, 0) }] };
        return item;
      },
    }),
    vscode.commands.registerCommand('shelf.open', (book) => { vscode.window.showInformationMessage(`${book.title} was written in ${book.year}`); }),
    vscode.commands.registerCommand('shelf.add', () => {
      const n = authors[1].books.length;
      authors[1].books.push({ title: `Robot Stories ${n}`, year: 1964 + n, author: authors[1] });
      count();
      changed.fire(undefined);
    }),
    vscode.commands.registerCommand('shelf.wish', () => { wishes.push(`Wish ${wishes.length + 1}`); wished.fire(undefined); }),
    vscode.commands.registerCommand('shelf.remove', (book) => {
      book.author.books = book.author.books.filter((b) => b !== book);
      count();
      changed.fire(undefined);
    }),
    vscode.commands.registerCommand('shelf.rename', (book) => { book.title = book.title.toUpperCase(); changed.fire(book); }),
    vscode.commands.registerCommand('shelf.find', () => view.reveal(authors[1].books[authors[1].books.length - 1], { select: true, focus: true })),
  );
  // Settings can be read as a group, and namespaces Bracer has nothing for do not stop an extension.
  const { sort, labels } = { ...vscode.workspace.getConfiguration('shelf') };
  console.log(`sorted by ${sort.by} ${sort.order} ${JSON.stringify(labels)}`);
  context.subscriptions.push(vscode.tasks.registerTaskProvider('shelf', {}), vscode.debug.onDidStartDebugSession(() => {}));
  vscode.commands.executeCommand('setContext', 'shelf.ready', true);
}

module.exports = { activate };
