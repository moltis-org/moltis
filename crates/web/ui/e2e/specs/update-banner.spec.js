const { expect, test } = require("../base-test");
const { watchPageErrors } = require("../helpers");

function seedUpdateGon(page, { update, deployPlatform }) {
	return page.addInitScript(
		({ seededUpdate, seededDeployPlatform }) => {
			let current;
			Object.defineProperty(window, "__MOLTIS__", {
				configurable: true,
				set(value) {
					const next = value ? { ...value } : {};
					next.update = seededUpdate;
					if (seededDeployPlatform !== undefined) {
						next.deploy_platform = seededDeployPlatform;
					}
					current = next;
				},
				get() {
					return current;
				},
			});
		},
		{ seededUpdate: update, seededDeployPlatform: deployPlatform },
	);
}

test.describe("Update banner", () => {
	test("shows Update now button and hides Docker command for host installs", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await seedUpdateGon(page, {
			update: {
				available: true,
				latest_version: "20260999.01",
				release_url: "https://github.com/moltis-org/moltis/releases/tag/20260999.01",
				in_container: false,
			},
		});

		await page.goto("/");

		const banner = page.locator("#updateBanner");
		await expect(banner).toBeVisible();
		await expect(page.locator("#updateLatestVersion")).toHaveText("v20260999.01");
		await expect(page.getByRole("button", { name: "Update now", exact: true })).toBeVisible();
		await expect(page.locator("#updateDockerCmd")).toBeHidden();
		expect(pageErrors).toEqual([]);
	});

	test("hides Update now button and shows Docker pull command for container installs", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await seedUpdateGon(page, {
			update: {
				available: true,
				latest_version: "20260999.02",
				release_url: "https://github.com/moltis-org/moltis/releases/tag/20260999.02",
				in_container: true,
				update_command: "docker pull ghcr.io/moltis-org/moltis:latest",
			},
		});

		await page.goto("/");

		const banner = page.locator("#updateBanner");
		await expect(banner).toBeVisible();
		await expect(page.locator("#updateLatestVersion")).toHaveText("v20260999.02");
		await expect(page.locator("#updateNowBtn")).toBeHidden();
		await expect(page.locator("#updateDockerCmd")).toBeVisible();
		await expect(page.locator("#updateDockerCmd")).toHaveText("docker pull ghcr.io/moltis-org/moltis:latest");
		expect(pageErrors).toEqual([]);
	});

	test("falls back to Docker command when deploy_platform is set", async ({ page }) => {
		const pageErrors = watchPageErrors(page);
		await seedUpdateGon(page, {
			update: {
				available: true,
				latest_version: "20260999.03",
				release_url: "https://github.com/moltis-org/moltis/releases/tag/20260999.03",
			},
			deployPlatform: "fly",
		});

		await page.goto("/");

		const banner = page.locator("#updateBanner");
		await expect(banner).toBeVisible();
		await expect(page.locator("#updateNowBtn")).toBeHidden();
		await expect(page.locator("#updateDockerCmd")).toBeVisible();
		await expect(page.locator("#updateDockerCmd")).toHaveText("docker pull ghcr.io/moltis-org/moltis:latest");

		await page.getByRole("button", { name: "Dismiss", exact: true }).click();
		await expect(banner).toBeHidden();
		expect(pageErrors).toEqual([]);
	});
});
