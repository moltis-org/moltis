// Swedish (images) locale strings

export default {
	title: "Sandlådor",
	description:
		"Containeravbilder som cachats av Moltis för körning i sandlåda. Du kan ta bort enskilda avbilder eller rensa alla. Bygg anpassade avbilder från en basavbild med apt-paket.",
	appleContainerNote:
		"Apple Container ger VM-isolerad körning men stöder inte att bygga avbilder. Docker (eller OrbStack) krävs utöver Apple Container för att bygga och cacha anpassade avbilder. Kommandon i sandlåda körs via Apple Container medan avbildsbyggen använder Docker.",
	sandboxDisabledHint:
		"Sandlådor är inaktiverade i molnmiljöer utan containermotor. Installera på en VM med Docker eller Apple Container för att aktivera den här funktionen.",
	noCachedImages: "Inga cachade avbilder.",
	pruneAll: "Rensa alla",
	pruning: "Rensar…",
	defaultImage: {
		title: "Standardavbild",
		description:
			"Basavbild som används för nya sessioner och projekt om inget annat anges. Lämna tomt för att använda den inbyggda standardavbilden (ubuntu:25.10).",
	},
	deleteImage: "Ta bort avbild",
	build: {
		title: "Bygg anpassad avbild",
		imageNameLabel: "Avbildsnamn",
		baseImageLabel: "Basavbild",
		packagesLabel: "Paket (åtskilda med mellanslag eller radbrytning)",
		buildButton: "Bygg",
		building: "Bygger…",
		buildingImage: "Bygger avbild…",
		checkingPackages: "Kontrollerar paket i basavbilden…",
		noPackages: "Ange minst ett paket.",
		builtTag: "Byggd: {{tag}}",
		errorPrefix: "Fel: {{message}}",
		allPresent: "Alla begärda paket finns redan i {{base}}: {{packages}}. Inget avbildsbygge behövs.",
		alreadyInBase: "Finns redan i {{base}}: {{present}}. Installerar endast: {{missing}}.",
	},
	backend: {
		appleContainer: "Apple Container (VM-isolerad)",
		docker: "Docker",
		cgroup: "cgroup (systemd-run)",
		restrictedHost: "Begränsad värd (env + rlimits)",
		wasm: "Wasmtime (WASM-isolerad)",
		none: "Ingen (körning på värden)",
		containerBackendLabel: "Containerbackend:",
	},
	recommendation: {
		noRuntimeMacos:
			"Ingen containermotor hittades. Installera Apple Container (macOS 26+) för VM-isolerad sandlådekörning, eller installera Docker som alternativ.",
		noRuntimeLinux:
			"Ingen containermotor hittades. Installera Docker för körning i sandlåda, eller se till att systemd är tillgängligt för cgroup-isolering.",
		noRuntimeGeneric: "Ingen containermotor hittades. Installera Docker för körning i sandlåda.",
		macosDockerTip:
			"Apple Container ger starkare isolering på VM-nivå på macOS 26+. Installera det för automatisk användning (Moltis föredrar det framför Docker). Kör: brew install container",
		linuxDockerTip:
			"Docker är ett bra val på Linux. För mer lättviktig isolering utan Docker-overhead stöds även sandlådekörning med systemd och cgroup.",
		restrictedHostTip:
			"Använder begränsad värdkörning (rensad miljö, rlimits). Installera Docker eller Apple Container för starkare isolering.",
		wasmTip:
			"Använder WASM-sandlåda med filsystemsisolering. Installera Docker eller Apple Container för isolering på containernivå.",
	},
	zvec: "Zvec (snabb vektor)",
	alertWarning: "Varning: ",
	alertTip: "Tips: ",
};
