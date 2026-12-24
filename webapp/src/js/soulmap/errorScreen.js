// Shown when the web app cannot start at all, maybe before any language file arrived.
import {connection} from "./connection";

const TEXTS = {
	en: {
		busy: ["The map is busy right now", "This page tries again by itself."],
		offline: ["The map cannot be reached", "This page tries again by itself."],
		other: ["The map could not be loaded", "Your browser needs <a href=\"https://get.webgl.org/webgl2/\">WebGL2</a> to show it."],
		retry: "Try again"
	},
	de: {
		busy: ["Die Karte ist gerade ausgelastet", "Die Seite versucht es von selbst noch einmal."],
		offline: ["Die Karte ist nicht erreichbar", "Die Seite versucht es von selbst noch einmal."],
		other: ["Die Karte konnte nicht geladen werden", "Dein Browser braucht <a href=\"https://get.webgl.org/webgl2/\">WebGL2</a>, um sie zu zeigen."],
		retry: "Erneut versuchen"
	}
};

export function showErrorScreen() {
	const texts = TEXTS[navigator.language.startsWith("de") ? "de" : "en"];
	const [title, hint] = texts[connection.problem ?? "other"];
	document.body.innerHTML = `
	<div id="bm-app-err">
		<div role="alert">
			<img src="assets/logo.png" alt="">
			<div class="bm-app-err-main">${title}</div>
			<div class="bm-app-err-hint">${hint}</div>
			<button type="button">${texts.retry}</button>
		</div>
	</div>`;
	document.querySelector("#bm-app-err button").addEventListener("click", () => location.reload());
	if (connection.problem) setTimeout(() => location.reload(), 5000);
}
