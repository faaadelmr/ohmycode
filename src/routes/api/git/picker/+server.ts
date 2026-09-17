import { json } from '@sveltejs/kit';
import type { RequestHandler } from './$types';
import fs from 'fs';
import path from 'path';
import os from 'os';

export const GET: RequestHandler = async ({ url }) => {
	// Get path from query, default to User Home or Current Dir
	let targetPath = url.searchParams.get('path') || os.homedir();

	try {
		// Resolve potential relative paths (~ or .)
		if (targetPath.startsWith('~')) {
			targetPath = path.join(os.homedir(), targetPath.slice(1));
		}

		// Windows drive root fix: D: -> D:\
		if (process.platform === 'win32' && /^[a-zA-Z]:$/.test(targetPath)) {
			targetPath = targetPath + '\\';
		}

		const resolvedPath = path.resolve(targetPath);

		if (!fs.existsSync(resolvedPath)) {
			return json(
				{
					success: false,
					error: 'Folder does not exist',
					currentPath: resolvedPath
				},
				{ status: 404 }
			);
		}

		// List only directories safely
		const entries = fs.readdirSync(resolvedPath, { withFileTypes: true });
		const dirDetails = entries
			.filter((entry) => {
				try {
					return entry.isDirectory() && !entry.name.startsWith('.');
				} catch {
					return false;
				}
			})
			.map((entry) => {
				let isGit = false;
				try {
					if (fs.existsSync(path.join(resolvedPath, entry.name, '.git'))) {
						isGit = true;
					}
				} catch {
					isGit = false;
				}
				return {
					name: entry.name,
					isGit
				};
			})
			.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }));

		const drives =
			process.platform === 'win32'
				? 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'
						.split('')
						.map((d) => `${d}:\\`)
						.filter((d) => {
							try {
								return fs.existsSync(d);
							} catch {
								return false;
							}
						})
				: [];

		const isGitRepo = fs.existsSync(path.join(resolvedPath, '.git'));
		const parent = path.dirname(resolvedPath);
		const parentPath = parent !== resolvedPath ? parent : null;

		return json({
			success: true,
			currentPath: resolvedPath,
			parentPath,
			directories: dirDetails.map((d) => d.name),
			dirDetails,
			drives,
			isGit: isGitRepo,
			sep: path.sep // Return OS separator (\ for win, / for others)
		});
	} catch (error) {
		return json({
			success: false,
			error: (error as Error).message || 'Access Denied or Folder Not Found',
			currentPath: targetPath
		});
	}
};
