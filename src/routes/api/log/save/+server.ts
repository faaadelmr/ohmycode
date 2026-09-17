import { json } from '@sveltejs/kit';
import type { RequestHandler } from './$types';
import { getLogsRoot, getSettings } from '$lib/server/settings';
import fs from 'fs';
import path from 'path';
import { getCurrentBranch, getLatestCommitField, readGitConfigValue, getFileAtRef } from '$lib/server/git';

/**
 * Derive the next sequential folder name for a given project.
 * Scans existing dirs for a leading number prefix and increments.
 *
 * Examples:
 *   (empty dir)         → "01. My Feature"
 *   ["01. Init"]        → "02. Fix Login"
 *   ["01. A", "03. B"]  → "04. New Thing"   (uses max, not count)
 */
function buildFolderName(projectLogsDir: string, title: string): string {
	let nextNum = 1;

	if (fs.existsSync(projectLogsDir)) {
		const nums = fs
			.readdirSync(projectLogsDir, { withFileTypes: true })
			.filter((e) => e.isDirectory())
			.map((e) => {
				const m = e.name.match(/^(\d+)\./);
				return m ? parseInt(m[1], 10) : 0;
			})
			.filter((n) => n > 0);

		if (nums.length > 0) {
			nextNum = Math.max(...nums) + 1;
		}
	}

	const paddedNum = String(nextNum).padStart(2, '0');

	// Strip characters that are illegal on Windows/macOS/Linux filesystems
	const safeTitle =
		title
			// eslint-disable-next-line no-control-regex
			.replace(/[<>:"/\\|?*\x00-\x1f]/g, '')
			.replace(/\s+/g, ' ')
			.trim()
			.slice(0, 80) || 'untitled';

	return `${paddedNum}. ${safeTitle}`;
}

export const POST: RequestHandler = async ({ request }) => {
	try {
		const { task, projectPath, includeGitCommit } = await request.json();

		if (!projectPath || !fs.existsSync(projectPath)) {
			return json({ success: false, error: 'Valid project path is required' }, { status: 400 });
		}

		const logsRoot = getLogsRoot();
		const projectName = path.basename(projectPath);
		const projectLogsDir = path.join(logsRoot, projectName);

		// ── Folder name: "01. TITLE" ──────────────────────────────────
		const folderName = buildFolderName(projectLogsDir, task.title);
		const targetDir = path.join(projectLogsDir, folderName);
		const oldFilesDir = path.join(targetDir, 'old_files');
		const changesFilesDir = path.join(targetDir, 'changes_files');

		if (!fs.existsSync(oldFilesDir)) {
			fs.mkdirSync(oldFilesDir, { recursive: true });
		}
		if (!fs.existsSync(changesFilesDir)) {
			fs.mkdirSync(changesFilesDir, { recursive: true });
		}

		// ── Always named readme.md ────────────────────────────────────
		const filePath = path.join(targetDir, 'readme.md');

		// Retrieve Git context
		let commitHash = 'N/A';
		let authorName = 'N/A';
		let commitDate = new Date().toISOString().split('T')[0];
		let branchName = 'main';

		if (fs.existsSync(projectPath)) {
			try {
				branchName = getCurrentBranch(projectPath);
			} catch {
				/* default to main */
			}

			try {
				const settings = getSettings();
				authorName =
					settings.gitAuthorName?.trim() || readGitConfigValue(projectPath, 'user.name') || 'N/A';
			} catch {
				/* default to N/A */
			}

			try {
				commitHash = getLatestCommitField(projectPath, '%h');
				const rawDate = getLatestCommitField(projectPath, '%ad', ['--date=short']);
				if (rawDate) {
					commitDate = rawDate;
				}
			} catch {
				/* default to current date */
			}
		}

		const folderMatch = folderName.match(/^(\d+)\.\s*(.*)$/);
		const seqNum = folderMatch ? folderMatch[1] : '01';
		const taskTitle = folderMatch ? folderMatch[2] : task.title;

		const filesLines =
			task.files && task.files.length > 0
				? task.files.map((f: string) => `  - ${f}`).join('\n')
				: '  - None';

		const notesLines =
			task.notes && task.notes.trim()
				? task.notes
						.split('\n')
						.map((line: string) => `  - ${line.trim()}`)
						.join('\n')
				: `  - ${task.description || 'No notes provided.'}`;

		const content = `
# ${seqNum}. ${taskTitle}

## Commit: ${commitHash}
- Author: ${authorName}
- Date: ${commitDate}
- Branch: ${branchName}
- Files Changed:
${filesLines}
- Notes:
${notesLines}
`.trim();

		fs.writeFileSync(filePath, content, 'utf8');

		// ── Copy impacted source files into changes_files/ and old_files/ ──
		const copiedChangesFiles: string[] = [];
		const copiedOldFiles: string[] = [];

		if (task.files && task.files.length > 0) {
			for (const relativeFile of task.files) {
				// 1. Save changes_files (working tree / current project state)
				const srcPath = path.resolve(projectPath, relativeFile);
				let currentContent: string | null = null;
				if (fs.existsSync(srcPath)) {
					const destChangesPath = path.join(changesFilesDir, relativeFile);
					const destChangesSubDir = path.dirname(destChangesPath);
					if (!fs.existsSync(destChangesSubDir)) {
						fs.mkdirSync(destChangesSubDir, { recursive: true });
					}
					try {
						currentContent = fs.readFileSync(srcPath, 'utf8');
						fs.writeFileSync(destChangesPath, currentContent, 'utf8');
						copiedChangesFiles.push(relativeFile);
					} catch (e) {
						console.error(`Failed to copy changes file ${relativeFile}:`, e);
					}
				}

				// 2. Save old_files (from Git tree before changes)
				// If a commit was just made or already present, compare with HEAD~1.
				const targetOldRef = (includeGitCommit || task.gitCommitHash) ? 'HEAD~1' : 'HEAD';
				let oldContent = getFileAtRef(projectPath, targetOldRef, relativeFile);

				// Safety: if oldContent equals currentContent (meaning changes were already committed into HEAD),
				// automatically look back one commit further (HEAD~1).
				if (oldContent !== null && currentContent !== null && oldContent === currentContent) {
					const prevContent = getFileAtRef(projectPath, 'HEAD~1', relativeFile);
					if (prevContent !== null) {
						oldContent = prevContent;
					}
				}

				if (oldContent !== null) {
					const destOldPath = path.join(oldFilesDir, relativeFile);
					const destOldSubDir = path.dirname(destOldPath);
					if (!fs.existsSync(destOldSubDir)) {
						fs.mkdirSync(destOldSubDir, { recursive: true });
					}
					try {
						fs.writeFileSync(destOldPath, oldContent, 'utf8');
						copiedOldFiles.push(relativeFile);
					} catch (e) {
						console.error(`Failed to write old file for ${relativeFile}:`, e);
					}
				}
			}

			// Safety: Also save static .diff files if fileDiffs is available
			if (task.fileDiffs && typeof task.fileDiffs === 'object') {
				const diffsDir = path.join(targetDir, 'diffs');
				for (const [diffFile, diffText] of Object.entries(task.fileDiffs)) {
					if (typeof diffText === 'string' && diffText.trim()) {
						const destDiffPath = path.join(diffsDir, `${diffFile}.diff`);
						const destDiffSubDir = path.dirname(destDiffPath);
						if (!fs.existsSync(destDiffSubDir)) {
							fs.mkdirSync(destDiffSubDir, { recursive: true });
						}
						try {
							fs.writeFileSync(destDiffPath, diffText, 'utf8');
						} catch {
							/* optional fallback */
						}
					}
				}
			}
		}

		return json({
			success: true,
			folderName,
			filePath,
			centralDir: targetDir,
			copiedCount: copiedChangesFiles.length,
			diffCount: Math.max(copiedChangesFiles.length, copiedOldFiles.length)
		});
	} catch (error) {
		console.error('Save Log Error:', error);
		return json({ success: false, error: (error as Error).message }, { status: 500 });
	}
};
