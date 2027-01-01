import grammar from '../editors/vscode/syntaxes/tangi.tmLanguage.json' with { type: 'json' };

export const palette = {
  light: { keyword: '#6935aa', pipe: '#00629d', placeholder: '#ac285a', operator: '#864406', type: '#00675e', constructor: '#913917', fn: '#174eb2', string: '#276629', number: '#9b2652', comment: '#516479' },
  dark: { keyword: '#cfadff', pipe: '#67daff', placeholder: '#ff93c2', operator: '#ffc483', type: '#59e2ce', constructor: '#ff9c78', fn: '#94bdff', string: '#a7df91', number: '#ffa7d4', comment: '#a2b3c9' },
};

const scopes = {
  keyword: ['keyword.control', 'keyword.other', 'storage.type', 'storage.modifier'],
  pipe: ['keyword.operator.pipe'],
  placeholder: ['constant.language.underscore', 'variable.language.pipe-input'],
  operator: ['keyword.operator'],
  type: ['support.type', 'entity.name.type'],
  constructor: ['support.constant.constructor', 'variable.language.tangi'],
  fn: ['entity.name.function'],
  string: ['string'],
  number: ['constant.numeric', 'constant.language.boolean'],
  comment: ['comment'],
};

export const tangi = {
  ...grammar,
  name: 'tangi',
  aliases: ['tg', 'tangi,ignore'],
  repository: {
    ...grammar.repository,
    types: {
      patterns: [
        { name: 'support.constant.constructor.tangi', match: '\\b(?:Some|None|Ok|Err)\\b' },
        ...grammar.repository.types.patterns,
      ],
    },
  },
};

function settings(mode) {
  return Object.entries(scopes).map(([role, names]) => ({
    scope: names.map(name => `source.tangi ${name}`),
    settings: { foreground: palette[mode][role] },
  }));
}

export const expressiveCode = {
  themes: ['github-dark', 'github-light'],
  shiki: { langs: [tangi] },
  customizeTheme(theme) {
    theme.settings.push(...settings(theme.type));
  },
};

// Inline Markdown has no language tag. Select Tangi expressions, never shell commands or paths.
export function inlineTangi(createHighlighter) {
  let engine;
  return () => async tree => {
    const nodes = [];
    function collect(node) {
      if (node.tagName === 'pre') return;
      if (node.tagName === 'code' && node.children.length === 1 && node.children[0].type === 'text') {
        const text = node.children[0].value;
        if (!text.includes("\n") && /^(?:if|else|match|fn|const|let|export|type|throw|try|catch|finally|never|readonly|typeof|_)(?:\b|$)|\|>|->|=>|^[\w.]+\(.*\)$|^(?:Option|Result|Array|Type)<|^(?:Std\.|r#|Some$|None$|Ok$|Err$)/.test(text)) nodes.push(node);
        return;
      }
      node.children?.forEach(collect);
    }
    collect(tree);
    if (!nodes.length) return;
    engine ??= createHighlighter({
      langs: [tangi],
      themes: ['light', 'dark'].map(type => ({ name: type, type, settings: settings(type) })),
    });
    const shiki = await engine;
    for (const node of nodes) {
      const [tokens] = shiki.codeToTokensWithThemes(node.children[0].value, { lang: 'tangi', themes: { light: 'light', dark: 'dark' } });
      node.children = tokens.map(({ content, variants }) => {
        const text = { type: 'text', value: content };
        if (variants.light.color === shiki.getTheme('light').fg) return text;
        return { type: 'element', tagName: 'span', properties: { style: `--tg-light:${variants.light.color};--tg-dark:${variants.dark.color}` }, children: [text] };
      });
    }
  };
}
