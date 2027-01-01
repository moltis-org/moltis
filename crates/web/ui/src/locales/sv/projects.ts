// Swedish (projects) locale strings

export default {
	title: "Kodarkiv",
	description:
		"Projekt kopplar sessioner till en kodkatalog. När en session är kopplad till ett projekt läses kontextfiler (CLAUDE.md, AGENTS.md, .cursorrules och regelkataloger) in automatiskt, genomsöks efter riskabla mönster för promptinjektion och infogas i systemprompten. Aktivera automatisk worktree för att ge varje session en egen git-gren för isolerat arbete.",
	autoDetectDescription:
		'<strong class="text-[var(--text)]">Identifiera automatiskt</strong> genomsöker vanliga kataloger i din hemmapp (<code class="font-mono text-xs">~/Projects</code>, <code class="font-mono text-xs">~/Developer</code>, <code class="font-mono text-xs">~/src</code>, <code class="font-mono text-xs">~/code</code>, <code class="font-mono text-xs">~/repos</code>, <code class="font-mono text-xs">~/workspace</code>, <code class="font-mono text-xs">~/dev</code>, <code class="font-mono text-xs">~/git</code>) och Superset-worktrees (<code class="font-mono text-xs">~/.superset/worktrees</code>) efter git-arkiv och lägger till dem som projekt.',
	clearAllHint: "Rensa alla tar bara bort kodarkiv från Moltis och raderar inget från disken.",
	noProjectsConfigured: "Inga projekt konfigurerade. Lägg till en katalog ovan eller använd automatisk identifiering.",
	confirmClearAll:
		"Rensa alla kodarkiv från Moltis? Det tar bara bort dem från listan och raderar inga filer på disken.",
	confirmClearAllButton: "Rensa alla",
	autoDetect: "Identifiera automatiskt",
	detecting: "Identifierar…",
	clearAll: "Rensa alla",
	clearing: "Rensar…",
	autoDetectTooltip: "Sök på vanliga platser efter git-arkiv och lägg till dem som projekt",
	clearAllTooltip: "Ta bort alla kodarkiv från listan i Moltis utan att radera filer på disken",
	pathInput: {
		directory: "Katalog",
		placeholder: "/sökväg/till/projekt",
	},
	badges: {
		auto: "auto",
		worktree: "worktree",
		setup: "initiering",
		teardown: "avslut",
		image: "avbild",
		indexed: "indexerad",
	},
	card: {
		systemPromptPrefix: "Systemprompt: ",
		editProject: "Redigera projekt",
		edit: "redigera",
		removeProject: "Ta bort projekt",
	},
	editForm: {
		label: "Etikett",
		labelPlaceholder: "Projektnamn",
		directory: "Katalog",
		directoryPlaceholder: "/sökväg/till/projekt",
		systemPrompt: "Systemprompt (valfritt)",
		systemPromptPlaceholder: "Extra instruktioner till LLM:en vid arbete med det här projektet...",
		setupCommand: "Initieringskommando",
		setupCommandPlaceholder: "t.ex. pnpm install",
		teardownCommand: "Avslutningskommando",
		teardownCommandPlaceholder: "t.ex. docker compose down",
		branchPrefix: "Grenprefix",
		branchPrefixPlaceholder: "standard: moltis",
		sandboxImage: "Sandlådeavbild",
		sandboxImagePlaceholder: "Standard (ubuntu:25.10)",
		autoWorktree: "Skapa git-worktree automatiskt per session",
		codeIndex: "Aktivera kodindexering (semantisk sökning)",
	},
};
