; O instalador do Windows (Inno Setup 6.7): copia o pacote, liga o serviço e mostra o QR code da
; conta no próprio assistente. Faz o mesmo que o instalar.ps1, na mesma pasta: um atualiza a
; instalação do outro, e o zap atualizar (que usa o instalar.ps1) atualiza os dois.
;
;   ISCC /DVersao=0.3.6 /DPacote=<pasta zap-x86_64-windows> /DManifesto=<zap.arquivos> zap.iss
;
; O Manifesto é a lista dos arquivos do pacote, um caminho relativo por linha: a instalação
; seguinte tira por ela o que o pacote novo não traz, e o desinstalador, o que a atualização pôs.
; Sem permissão de administrador: tudo fica no perfil do usuário.

[Setup]
; O instalar.ps1 atualiza a versão mostrada em Aplicativos instalados por este AppId.
AppId=zap-WSjunior
AppName=zap
AppVersion={#Versao}
AppVerName=zap {#Versao}
AppPublisher=WSjunior
AppPublisherURL=https://github.com/WSjunior/zap
VersionInfoVersion={#Copy(Versao, 1, Pos("-", Versao + "-") - 1)}
DefaultDirName={localappdata}\Programs\zap
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; Boas-vindas, cópia, QR code e fim: nada para escolher (outra pasta: /DIR=).
DisableWelcomePage=no
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
; Quem encerra o zap aberto é o PrepareToInstall, com a parada ordenada do serviço.
CloseApplications=no
ChangesEnvironment=yes
UninstallDisplayIcon={app}\bin\zap-cliente.exe
SetupIconFile=..\desktop\zap.ico
WizardStyle=modern dynamic
WizardSizePercent=120
WizardImageFile=lateral.png
WizardSmallImageFile=pequena.png
Compression=lzma2/max
SolidCompression=yes
OutputBaseFilename=zap-instalador-windows

[Languages]
Name: "pt"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Messages]
WelcomeLabel1=Instalar o zap
WelcomeLabel2=O WhatsApp numa janela própria, fora do navegador.%n%nTenha o celular por perto: depois de copiar os arquivos, este instalador mostra o QR code para conectar a sua conta.
FinishedHeadingLabel=O zap está instalado
FinishedLabelNoIcons=O zap abre sozinho com o Windows e fica no ícone perto do relógio. Para abrir a janela, use o atalho zap do menu Iniciar.
FinishedLabel=O zap abre sozinho com o Windows e fica no ícone perto do relógio. Para abrir a janela, use o atalho zap do menu Iniciar.
ClickNext=
ClickFinish=

[Files]
Source: "{#Pacote}\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion
Source: "{#Manifesto}"; DestDir: "{app}"; DestName: "zap.arquivos"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\zap"; Filename: "{app}\bin\zapw.exe"; Parameters: "abrir"; IconFilename: "{app}\bin\zap-cliente.exe"; Comment: "zap"

[Registry]
; O vigia dos serviços sobe com a sessão.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "zap"; ValueData: """{app}\bin\zapw.exe"" servicos"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\bin\zapw.exe"; Parameters: "servicos"; Flags: nowait
Filename: "{app}\bin\zapw.exe"; Parameters: "abrir"; Description: "Abrir o zap"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\bin\*.velho"
Type: dirifempty; Name: "{app}\lib\gstreamer-1.0"
Type: dirifempty; Name: "{app}\lib"
Type: dirifempty; Name: "{app}\bin"
Type: dirifempty; Name: "{app}"

[Code]
const
  AMBIENTE = 'Environment';
  INTERVALO_QR = 300;

var
  PaginaQr: TWizardPage;
  ImagemQr: TBitmapImage;
  Situacao: TNewStaticText;
  OutroQr: TNewButton;
  Relogio: LongWord;
  { Quantas vezes o QR code foi pedido. }
  Pedidos: Integer;
  { O último estado.txt mostrado, e se algum QR code chegou à tela. }
  EstadoMostrado: String;
  MostrouQr: Boolean;
  { O serviço foi parado e a cópia ainda não terminou. }
  Parado: Boolean;

function SetTimer(Janela, Id, Intervalo, Funcao: LongWord): LongWord;
  external 'SetTimer@user32.dll stdcall setuponly';
function KillTimer(Janela, Id: LongWord): Boolean;
  external 'KillTimer@user32.dll stdcall setuponly';

{ ---- O zap que já roda desta pasta ---- }

{ Encerra à força o que ainda roda da pasta (a bandeja, a janela, o ffmpeg). }
procedure EncerrarProcessos;
var
  Localizador, Wmi, Processos, Processo: Variant;
  I: Integer;
  Pasta: String;
begin
  try
    Pasta := AddBackslash(ExpandConstant('{app}')) + 'bin\';
    StringChangeEx(Pasta, '\', '\\', True);
    StringChangeEx(Pasta, '''', '\''', True);
    Localizador := CreateOleObject('WbemScripting.SWbemLocator');
    Wmi := Localizador.ConnectServer('.', 'root\cimv2');
    { O _ e o [ são curingas do LIKE: a pasta com eles casa do mesmo jeito. }
    Processos := Wmi.ExecQuery(
      'SELECT * FROM Win32_Process WHERE ExecutablePath LIKE ''' + Pasta + '%''');
    for I := 0 to Processos.Count - 1 do
    begin
      Processo := Processos.ItemIndex(I);
      Processo.Terminate(0);
    end;
    if Processos.Count > 0 then
      Sleep(1000);
  except
    Log('Processos do zap: ' + GetExceptionMessage);
  end;
end;

{ A parada ordenada: o vigia sai e cada serviço fecha a ligação em andamento e a sessão. }
procedure PararZap;
var
  Zap: String;
  Codigo: Integer;
begin
  Zap := ExpandConstant('{app}\bin\zap.exe');
  if FileExists(Zap) then
    if not Exec(Zap, 'servicos parar', '', SW_HIDE, ewWaitUntilTerminated, Codigo) or (Codigo <> 0) then
      Log('O zap servicos parar falhou; o que sobrou sai à força.');
  EncerrarProcessos;
end;

{ Apaga os arquivos que a instalação ou a atualização anterior pôs. }
procedure ApagarDoManifesto;
var
  Linhas: TArrayOfString;
  Manifesto: String;
  I: Integer;
begin
  Manifesto := ExpandConstant('{app}\zap.arquivos');
  if not LoadStringsFromFile(Manifesto, Linhas) then
    Exit;
  for I := 0 to GetArrayLength(Linhas) - 1 do
    if (Trim(Linhas[I]) <> '') and (Pos('..', Linhas[I]) = 0) then
      DeleteFile(ExpandConstant('{app}\') + Trim(Linhas[I]));
  DeleteFile(Manifesto);
end;

{ ---- O comando zap no terminal ---- }

{ O PATH do usuário sem a pasta do zap, com as variáveis como estão no registro. }
function PathSemZap(Bin: String; var Tinha: Boolean): String;
var
  Resto, Parte: String;
  P: Integer;
begin
  Result := '';
  Tinha := False;
  if not RegQueryStringValue(HKCU, AMBIENTE, 'Path', Resto) then
    Exit;
  while Resto <> '' do
  begin
    P := Pos(';', Resto + ';');
    Parte := Copy(Resto, 1, P - 1);
    Delete(Resto, 1, P);
    if CompareText(RemoveBackslashUnlessRoot(Parte), Bin) = 0 then
      Tinha := True
    else if Parte <> '' then
    begin
      if Result <> '' then
        Result := Result + ';';
      Result := Result + Parte;
    end;
  end;
end;

procedure PorNoPath;
var
  Bin, Caminhos: String;
  Tinha: Boolean;
begin
  Bin := ExpandConstant('{app}\bin');
  Caminhos := PathSemZap(Bin, Tinha);
  if Tinha then
    Exit;
  if Caminhos <> '' then
    Caminhos := Caminhos + ';';
  RegWriteExpandStringValue(HKCU, AMBIENTE, 'Path', Caminhos + Bin);
end;

procedure TirarDoPath;
var
  Caminhos: String;
  Tinha: Boolean;
begin
  Caminhos := PathSemZap(ExpandConstant('{app}\bin'), Tinha);
  if Tinha then
    RegWriteExpandStringValue(HKCU, AMBIENTE, 'Path', Caminhos);
end;

{ ---- A página do QR code ---- }

{ Uma pasta por pedido: o zap qr do pedido anterior pode ainda estar gravando na dele. }
function PastaQr: String;
begin
  Result := ExpandConstant('{tmp}\qr-') + IntToStr(Pedidos);
end;

procedure Mostrar(Texto: String; ComImagem, ComBotao: Boolean);
begin
  Situacao.Caption := Texto;
  ImagemQr.Visible := ComImagem;
  OutroQr.Visible := ComBotao;
end;

{ Roda o zap qr, que grava o QR code e o andamento na PastaQr até a conta conectar. }
procedure PedirQr;
var
  Codigo: Integer;
begin
  Pedidos := Pedidos + 1;
  ForceDirectories(PastaQr);
  EstadoMostrado := '';
  Mostrar('Preparando o QR code…', False, False);
  if not Exec(ExpandConstant('{app}\bin\zap.exe'),
    Format('qr --pasta "%s" --lado %d', [PastaQr, ImagemQr.Width]),
    '', SW_HIDE, ewNoWait, Codigo) then
    Mostrar('Não foi possível gerar o QR code: ' + SysErrorMessage(Codigo), False, True);
end;

procedure PararRelogio;
begin
  if Relogio <> 0 then
    KillTimer(0, Relogio);
  Relogio := 0;
end;

procedure ConferirQr(Janela, Mensagem, Id, Hora: LongWord);
var
  Lido: AnsiString;
  Estado: String;
begin
  if not LoadStringFromFile(PastaQr + '\estado.txt', Lido) then
    Exit;
  Estado := Trim(String(Lido));
  if (Estado = '') or (Estado = EstadoMostrado) then
    Exit;
  if Copy(Estado, 1, 3) = 'qr ' then
  begin
    try
      ImagemQr.Bitmap.LoadFromFile(PastaQr + '\' + Copy(Estado, 4, Length(Estado)));
    except
      { O antivírus pode segurar o arquivo novo: tenta de novo na próxima volta. }
      Exit;
    end;
    MostrouQr := True;
    Mostrar('O QR code se renova sozinho.', True, False);
  end
  else if Estado = 'conectando' then
    Mostrar('O celular aceitou. Conectando…', False, False)
  else if Estado = 'conectado' then
  begin
    PararRelogio;
    WizardForm.NextButton.Caption := SetupMessage(msgButtonNext);
    Mostrar('Conta conectada!' + #13#10#13#10 +
      'O celular está enviando as suas conversas; elas aparecem na janela aos poucos.', False, False);
    { Quem reinstala com a conta já conectada não tem o que fazer aqui. }
    if not MostrouQr then
      WizardForm.NextButton.OnClick(WizardForm.NextButton);
  end
  else if Estado = 'vencido' then
    Mostrar('O QR code venceu sem ser lido.', False, True)
  else if Estado = 'erro' then
    Mostrar('Não foi possível gerar o QR code. Confira a internet e tente de novo.', False, True);
  EstadoMostrado := Estado;
end;

procedure ClicarOutroQr(Botao: TObject);
begin
  PedirQr;
end;

procedure InitializeWizard;
var
  Passos: TNewStaticText;
  Lado, Esquerda: Integer;
begin
  PaginaQr := CreateCustomPage(wpInstalling, 'Conectar a sua conta',
    'Leia o QR code com o celular.');
  Lado := PaginaQr.SurfaceHeight;
  if Lado > PaginaQr.SurfaceWidth - ScaleX(240) then
    Lado := PaginaQr.SurfaceWidth - ScaleX(240);
  Esquerda := PaginaQr.SurfaceWidth - Lado;

  Passos := TNewStaticText.Create(PaginaQr);
  Passos.Parent := PaginaQr.Surface;
  Passos.AutoSize := False;
  Passos.WordWrap := True;
  Passos.SetBounds(0, 0, Esquerda - ScaleX(16), ScaleY(170));
  Passos.Caption :=
    '1. Abra o WhatsApp no celular.' + #13#10#13#10 +
    '2. Toque em Mais opções (Android) ou Configurações (iPhone) e em Dispositivos conectados.' + #13#10#13#10 +
    '3. Toque em Conectar dispositivo e aponte a câmera para o QR code.';

  Situacao := TNewStaticText.Create(PaginaQr);
  Situacao.Parent := PaginaQr.Surface;
  Situacao.AutoSize := False;
  Situacao.WordWrap := True;
  Situacao.Font.Style := [fsBold];
  Situacao.SetBounds(0, ScaleY(176), Esquerda - ScaleX(16), ScaleY(70));

  OutroQr := TNewButton.Create(PaginaQr);
  OutroQr.Parent := PaginaQr.Surface;
  OutroQr.Caption := 'Gerar outro QR code';
  OutroQr.SetBounds(0, ScaleY(210), ScaleX(150), WizardForm.NextButton.Height);
  OutroQr.OnClick := @ClicarOutroQr;

  ImagemQr := TBitmapImage.Create(PaginaQr);
  ImagemQr.Parent := PaginaQr.Surface;
  ImagemQr.SetBounds(Esquerda, 0, Lado, Lado);
  { Sem esticar: os módulos do QR code ficam todos do mesmo tamanho. }
  ImagemQr.Center := True;
  ImagemQr.BackColor := clWhite;
end;

{ ---- O assistente ---- }

function PrepareToInstall(var PrecisaReiniciar: Boolean): String;
begin
  Result := '';
  Parado := True;
  PararZap;
end;

procedure CurStepChanged(Passo: TSetupStep);
begin
  if Passo = ssInstall then
    ApagarDoManifesto
  else if Passo = ssPostInstall then
  begin
    PorNoPath;
    Parado := False;
  end;
end;

procedure CurPageChanged(Pagina: Integer);
begin
  if WizardSilent then
    Exit;
  { Sem outra página antes da cópia, o botão da primeira já instala. }
  if Pagina = wpWelcome then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
  if Pagina = PaginaQr.ID then
  begin
    WizardForm.NextButton.Caption := '&Pular';
    PedirQr;
    Relogio := SetTimer(0, 0, INTERVALO_QR, CreateCallback(@ConferirQr));
  end
  else
    PararRelogio;
end;

procedure DeinitializeSetup;
var
  Codigo: Integer;
begin
  PararRelogio;
  { A cópia falhou no meio: o vigia que rodava volta. }
  if Parado and FileExists(ExpandConstant('{app}\bin\zapw.exe')) then
    Exec(ExpandConstant('{app}\bin\zapw.exe'), 'servicos', '', SW_HIDE, ewNoWait, Codigo);
end;

procedure CurUninstallStepChanged(Passo: TUninstallStep);
begin
  if Passo = usUninstall then
  begin
    PararZap;
    ApagarDoManifesto;
    TirarDoPath;
  end;
end;
