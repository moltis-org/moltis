// Swedish (sessions) locale strings

export default {
	welcome: {
		greeting: "Hej!",
		greetingWithName: "Hej, {{name}}!",
		noProviders: {
			title: "Inga LLM-leverantörer konfigurerade",
			description: "Konfigurera minst en leverantör för att börja chatta.",
		},
	},
	tabs: {
		sessions: "Sessioner",
		cron: "Cron",
	},
	list: {
		newSession: "Ny session",
		clearAll: "Rensa",
		clearAllConfirm: "Ta bort {{count}} session? Huvud-, Telegram- och cron-sessioner behålls.",
		clearAllConfirmPlural: "Ta bort {{count}} sessioner? Huvud-, Telegram- och cron-sessioner behålls.",
		clearing: "Rensar…",
	},
	header: {
		fork: "Förgrena",
		forkTooltip: "Förgrena session",
		share: "Dela",
		shareTooltip: "Dela ögonblicksbild",
		clear: "Rensa",
		clearTooltip: "Rensa session",
		clearing: "Rensar…",
		delete: "Ta bort",
		deleteTooltip: "Ta bort session",
		deleteConfirm: "Ta bort den här sessionen?",
		deleteWorktreeConfirm: "Det finns ej incheckade ändringar i worktree. Tvinga borttagning?",
		renameTooltip: "Klicka för att byta namn",
	},
	item: {
		activeTelegram: "Aktiv Telegram-session",
		inactiveTelegram: "Telegram-session (inaktiv)",
		fork: "fork@{{point}}",
	},
	meta: {
		tokenUsage: "{{inTokens}} in / {{outTokens}} ut",
		modelProvider: "{{provider}} / {{model}}",
	},
	actions: {
		clearFailed: "Rensningen misslyckades",
	},
	share: {
		linkCopied: "Delningslänk kopierad",
		privateNotice: "En privat länk innehåller en nyckel – dela den bara med personer du litar på",
		createFailed: "Det gick inte att skapa delningslänk",
	},
	search: {
		noResults: "Inga träffar",
		placeholder: "Sök sessioner…",
	},
	projects: {
		allSessions: "Alla sessioner",
		noMatching: "Inga matchande projekt",
		filterTooltip: "Filtrera sessioner efter projekt",
	},
};
