import { json } from '@sveltejs/kit';
import type { RequestHandler } from './$types';
import { getLogsRoot } from '$lib/server/settings';
import { computeFilesDiff, runGit } from '$lib/server/git';
import fs from 'fs';
import path from 'path';

function resolveSafeChildPath(root: string, relativeFile: string) {
	const fullPath = path.resolve(root, relativeFile);
	const relativePath = path.relative(root, fullPath);

	if (relativePath.startsWith('..') || path.isAbsolute(relativePath)) return null;
	return fullPath;
}

export const GET: RequestHandler = async ({ url }) => {
	const projectPath = url.searchParams.get('projectPath');
	const relativeFile = url.searchParams.get('file');
	const logFolder = url.searchParams.get('logFolder');
	const createdAt = url.searchParams.get('createdAt');
	const commitParam = url.searchParams.get('commit');

	if (!projectPath || !relativeFile) {
		return json({ success: false, error: 'Missing required parameters' }, { status: 400 });
	}

	try {
		const logsRoot = getLogsRoot();
		const projectName = path.basename(projectPath);
		const folderCandidates: string[] = [];

		if (logFolder?.trim()) {
			const safeLogFolder = logFolder.replace(/\.\./g, '').replace(/^[/\\]+/, '');
			folderCandidates.push(path.join(logsRoot, projectName, safeLogFolder));
		}

		if (createdAt) {
			const date = new Date(Number(createdAt));
			if (!isNaN(date.getTime())) {
				const year = date.getFullYear();
				const month = String(date.getMonth() + 1).padStart(2, '0');
				const day = String(date.getDate()).padStart(2, '0');
				const dateFolderName = `${year}${month}${day}`;
				folderCandidates.push(path.join(logsRoot, projectName, dateFolderName));
			}
		}

		// Also discover all subdirectories in the project's logs directory (e.g. "01. niche", custom titles)
		const projectDir = path.join(logsRoot, projectName);
		if (fs.existsSync(projectDir)) {
			try {
				const entries = fs.readdirSync(projectDir, { withFileTypes: true });
				for (const entry of entries) {
					if (entry.isDirectory()) {
						const subFolder = path.join(projectDir, entry.name);
						if (!folderCandidates.includes(subFolder)) {
							folderCandidates.push(subFolder);
						}
					}
				}
			} catch {
				/* ignore directory read error */
			}
		}

		// 1. Primary: Dynamic diff comparison between old_files and changes_files
		for (const folder of folderCandidates) {
			const oldPath =
				resolveSafeChildPath(path.join(folder, 'old_files'), relativeFile) ||
				resolveSafeChildPath(path.join(folder, 'old files'), relativeFile);

			const changesPath =
				resolveSafeChildPath(path.join(folder, 'changes_files'), relativeFile) ||
				resolveSafeChildPath(path.join(folder, 'changes files'), relativeFile) ||
				resolveSafeChildPath(path.join(folder, 'files'), relativeFile);

			const oldExists = Boolean(oldPath && fs.existsSync(oldPath));
			const changesExists = Boolean(changesPath && fs.existsSync(changesPath));

			if (oldExists || changesExists) {
				const diff = computeFilesDiff(
					oldExists && oldPath ? oldPath : '',
					changesExists && changesPath ? changesPath : ''
				);
				if (diff && diff.trim()) {
					return json({ success: true, diff });
				}
			}
		}

		// 2. Fallback: Legacy static diff file (.diff)
		for (const folder of folderCandidates) {
			const diffPath = resolveSafeChildPath(path.join(folder, 'diffs'), `${relativeFile}.diff`);
			if (diffPath && fs.existsSync(diffPath)) {
				const staticDiff = fs.readFileSync(diffPath, 'utf8');
				if (staticDiff && staticDiff.trim()) {
					return json({ success: true, diff: staticDiff });
				}
			}
		}

		// 3. Fallback: Recover diff from Git commit hash recorded in readme.md or query param
		const commitCandidate = commitParam || (() => {
			for (const folder of folderCandidates) {
				const readmePath = path.join(folder, 'readme.md');
				if (fs.existsSync(readmePath)) {
					const readmeContent = fs.readFileSync(readmePath, 'utf8');
					const commitMatch = readmeContent.match(/## Commit:\s*([a-f0-9]{5,40})/i);
					if (commitMatch && commitMatch[1]) return commitMatch[1];
				}
			}
			return null;
		})();

		if (commitCandidate) {
			try {
				const cleanFile = relativeFile.replace(/\\/g, '/');
				let gitDiff = '';
				try {
					gitDiff = runGit(
						projectPath,
						['show', '--format=', '--strip-trailing-cr', '-U3', commitCandidate, '--', cleanFile],
						{ timeout: 10000 }
					);
				} catch {
					gitDiff = runGit(
						projectPath,
						['diff', `${commitCandidate}~1`, commitCandidate, '--', cleanFile],
						{ timeout: 10000 }
					);
				}

				if (gitDiff && gitDiff.trim()) {
					return json({ success: true, diff: gitDiff });
				}
			} catch {
				/* continue fallback */
			}
		}

		return json({ success: true, diff: '' });
	} catch (error) {
		return json({ success: false, error: (error as Error).message }, { status: 500 });
	}
};
