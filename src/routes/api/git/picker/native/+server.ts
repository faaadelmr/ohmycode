import { json } from '@sveltejs/kit';
import type { RequestHandler } from './$types';
import { execFile } from 'child_process';
import util from 'util';
import fs from 'fs';

const execFileAsync = util.promisify(execFile);

export const GET: RequestHandler = async ({ url }) => {
	try {
		const initialPath = url.searchParams.get('initialPath') || '';
		const validInitialPath = initialPath && fs.existsSync(initialPath) ? initialPath : '';

		// PowerShell script to open the native Windows Folder Browser Dialog with AutoUpgradeEnabled and TopMost
		const psScript = `
			Add-Type -AssemblyName System.Windows.Forms;
			$dialog = New-Object System.Windows.Forms.FolderBrowserDialog;
			$dialog.Description = 'Select Project Folder';
			$dialog.ShowNewFolderButton = $true;
			if ($dialog | Get-Member -Name AutoUpgradeEnabled) {
				$dialog.AutoUpgradeEnabled = $true;
			}
			$initPath = $env:OHMYCODE_PICK_PATH;
			if ($initPath -and (Test-Path -LiteralPath $initPath)) {
				$dialog.SelectedPath = $initPath;
			}
			$topForm = New-Object System.Windows.Forms.Form;
			$topForm.TopMost = $true;
			$topForm.TopLevel = $true;
			[void]$topForm.Handle;
			$res = $dialog.ShowDialog($topForm);
			$topForm.Dispose();
			if ($res -eq [System.Windows.Forms.DialogResult]::OK) {
				Write-Output $dialog.SelectedPath;
			}
		`;

		const { stdout } = await execFileAsync(
			'powershell',
			['-NoProfile', '-STA', '-WindowStyle', 'Hidden', '-Command', psScript],
			{
				encoding: 'utf8',
				windowsHide: true,
				timeout: 60000,
				env: {
					...process.env,
					OHMYCODE_PICK_PATH: validInitialPath
				}
			}
		);

		const output = stdout.trim();

		if (output) {
			return json({ success: true, path: output });
		} else {
			return json({ success: false, cancelled: true, error: 'User cancelled folder selection' });
		}
	} catch (error) {
		console.error('Native Picker Error:', error);
		return json(
			{
				success: false,
				error: 'Failed to open native folder browser',
				raw: (error as Error).message
			},
			{ status: 500 }
		);
	}
};

