// The buttons of the web app are plain elements: Enter and Space press the focused one, and Escape
// closes the menu. Capturing, so that the map does not move with the same key.
export function keyboardControls(app) {
	document.addEventListener("keydown", event => {
		if (event.key === "Escape" && app.mainMenu.isOpen) {
			app.mainMenu.closeAll();
		} else if ((event.key === "Enter" || event.key === " ") && event.target.getAttribute?.("role") === "button") {
			event.preventDefault();
			event.stopPropagation();
			event.target.click();
		}
	}, true);
}
